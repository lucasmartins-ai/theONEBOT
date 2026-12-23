package main

import "sync/atomic"

// ptBR holds the owner's language choice: English by default, pt-BR as an
// option. nexus-daemon owns the choice and sends it in the `ipc.hello` reply
// and in a `language.changed` notification (see IPCClient).
var ptBR atomic.Bool

func setLanguage(id string) { ptBR.Store(id == "pt") }

// tr picks the text for the current language. Texts written for the log stay
// in English and do not go through here.
func tr(en, pt string) string {
	if ptBR.Load() {
		return pt
	}
	return en
}
