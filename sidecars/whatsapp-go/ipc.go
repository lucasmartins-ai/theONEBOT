package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"sync"
	"sync/atomic"
	"time"
)

type ipcConnState struct {
	conn    net.Conn
	writeMu sync.Mutex
	mu      sync.Mutex
	pending map[string]chan rpcResponse
	// langChanged is set once a `language.changed` arrived on this connection.
	langChanged bool
}

func (s *ipcConnState) writeFrame(payload []byte, deadline time.Time) error {
	s.writeMu.Lock()
	defer s.writeMu.Unlock()
	if !deadline.IsZero() {
		_ = s.conn.SetWriteDeadline(deadline)
		defer func() { _ = s.conn.SetWriteDeadline(time.Time{}) }()
	}
	_, err := s.conn.Write(payload)
	return err
}

func (s *ipcConnState) closePending() {
	s.mu.Lock()
	for id, ch := range s.pending {
		close(ch)
		delete(s.pending, id)
	}
	s.mu.Unlock()
}

// IPCClient speaks NDJSON JSON-RPC 2.0 over the nexus-daemon Unix Domain Socket.
type IPCClient struct {
	socketPath string
	token      string
	clientName string
	onNotify   func(method string, params json.RawMessage)

	mu     sync.Mutex
	active *ipcConnState
	nextID atomic.Uint64
}

type rpcRequest struct {
	JSONRPC string `json:"jsonrpc"`
	ID      string `json:"id,omitempty"`
	Method  string `json:"method"`
	Params  any    `json:"params,omitempty"`
}

type rpcError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

type rpcResponse struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      string          `json:"id,omitempty"`
	Method  string          `json:"method,omitempty"`
	Params  json.RawMessage `json:"params,omitempty"`
	Result  json.RawMessage `json:"result,omitempty"`
	Error   *rpcError       `json:"error,omitempty"`
}

func NewIPCClient(socketPath, token, clientName string, onNotify func(string, json.RawMessage)) *IPCClient {
	return &IPCClient{
		socketPath: socketPath,
		token:      token,
		clientName: clientName,
		onNotify:   onNotify,
	}
}

// Connect dials the Unix socket, authenticates with `ipc.hello` on the private
// connection state, and publishes it as active only after handshake succeeds.
func (c *IPCClient) Connect(ctx context.Context) error {
	var d net.Dialer
	conn, err := d.DialContext(ctx, "unix", c.socketPath)
	if err != nil {
		return fmt.Errorf("dial ipc socket %s: %w", c.socketPath, err)
	}

	st := &ipcConnState{
		conn:    conn,
		pending: make(map[string]chan rpcResponse),
	}
	go c.readLoop(st)

	var helloResp struct {
		OK       bool   `json:"ok"`
		Language string `json:"language"`
	}
	if err := c.callOn(ctx, st, "ipc.hello", map[string]any{
		"token":  c.token,
		"client": c.clientName,
	}, &helloResp); err != nil {
		_ = conn.Close()
		return fmt.Errorf("ipc.hello failed: %w", err)
	}
	if !helloResp.OK {
		_ = conn.Close()
		return errors.New("ipc.hello rejected by daemon")
	}
	st.mu.Lock()
	// readLoop may already have applied a change sent after this reply; that one is newer.
	if !st.langChanged {
		setLanguage(helloResp.Language)
	}
	st.mu.Unlock()

	c.mu.Lock()
	prev := c.active
	c.active = st
	c.mu.Unlock()
	if prev != nil {
		_ = prev.conn.Close()
	}
	return nil
}

func (c *IPCClient) Close() error {
	c.mu.Lock()
	st := c.active
	c.active = nil
	c.mu.Unlock()
	if st != nil {
		return st.conn.Close()
	}
	return nil
}

func (c *IPCClient) Call(ctx context.Context, method string, params any, out any) error {
	c.mu.Lock()
	st := c.active
	c.mu.Unlock()
	if st == nil {
		return errors.New("ipc not connected")
	}
	return c.callOn(ctx, st, method, params, out)
}

func (c *IPCClient) callOn(ctx context.Context, st *ipcConnState, method string, params any, out any) error {
	id := fmt.Sprintf("req_%d", c.nextID.Add(1))
	ch := make(chan rpcResponse, 1)

	payload, err := json.Marshal(rpcRequest{
		JSONRPC: "2.0",
		ID:      id,
		Method:  method,
		Params:  params,
	})
	if err != nil {
		return err
	}
	payload = append(payload, '\n')

	st.mu.Lock()
	st.pending[id] = ch
	st.mu.Unlock()

	deadline, hasDeadline := ctx.Deadline()
	if !hasDeadline {
		deadline = time.Now().Add(30 * time.Second)
	}
	if err := st.writeFrame(payload, deadline); err != nil {
		st.mu.Lock()
		delete(st.pending, id)
		st.mu.Unlock()
		return err
	}

	select {
	case <-ctx.Done():
		st.mu.Lock()
		delete(st.pending, id)
		st.mu.Unlock()
		return ctx.Err()
	case resp, ok := <-ch:
		if !ok {
			return errors.New("ipc connection closed while awaiting reply")
		}
		if resp.Error != nil {
			return fmt.Errorf("rpc error %d: %s", resp.Error.Code, resp.Error.Message)
		}
		if out != nil && len(resp.Result) > 0 {
			return json.Unmarshal(resp.Result, out)
		}
		return nil
	}
}

func (c *IPCClient) readLoop(st *ipcConnState) {
	scanner := bufio.NewScanner(st.conn)
	scanner.Buffer(make([]byte, 4096), 2*1024*1024)
	for scanner.Scan() {
		line := scanner.Bytes()
		if len(line) == 0 {
			continue
		}
		var msg rpcResponse
		if err := json.Unmarshal(line, &msg); err != nil {
			continue
		}
		if msg.ID != "" {
			st.mu.Lock()
			ch, ok := st.pending[msg.ID]
			if ok {
				delete(st.pending, msg.ID)
			}
			st.mu.Unlock()
			if ok {
				ch <- msg
				close(ch)
			}
			continue
		}
		if msg.Method == "language.changed" {
			// Handled here, not in a goroutine, so two quick changes keep their order.
			var p struct {
				Language string `json:"language"`
			}
			if json.Unmarshal(msg.Params, &p) == nil {
				st.mu.Lock()
				st.langChanged = true
				setLanguage(p.Language)
				st.mu.Unlock()
			}
			continue
		}
		if msg.Method != "" && c.onNotify != nil {
			go c.onNotify(msg.Method, msg.Params)
		}
	}

	// Only clear pending calls belonging to THIS connection state.
	st.closePending()
	c.mu.Lock()
	if c.active == st {
		c.active = nil
	}
	c.mu.Unlock()
	_ = st.conn.Close()
}

// ConnectWithRetry bounds each handshake attempt to 10s and retries with
// backoff until connected or ctx is cancelled.
func (c *IPCClient) ConnectWithRetry(ctx context.Context) error {
	backoff := 500 * time.Millisecond
	for {
		attemptCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
		err := c.Connect(attemptCtx)
		cancel()
		if err == nil {
			return nil
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(backoff):
			if backoff < 5*time.Second {
				backoff *= 2
			}
		}
	}
}
