# Signals script

[Português abaixo](#script-de-sinais)

theONEBOT can write a morning, midday and evening briefing, suggest Ideas and copy your reports into the Library. It needs something to read first: a script of yours that prints your signals as JSON. Without one, those three features stay off and no model is called for them.

## Connect it

Point `NEXUS_HARVESTER_SCRIPT` at the script and restart the daemon. theONEBOT runs only that file, with `python3`; it never looks for a script anywhere else.

```sh
export NEXUS_HARVESTER_SCRIPT="$HOME/signals.py"
```

The desktop app passes its own environment to the daemon, so start it from a terminal where the variable is set.

The script receives `--ledger-db <path>` and `--heartbeat <path>` when those files exist, has 15 seconds to finish and may print up to 256 KB. Its environment holds only `PATH`, `HOME`, `USER`, `LANG`, `LC_ALL` and `TMPDIR`. Known secrets are redacted before anything is stored or sent to a model, and a source that contains a private key is dropped whole.

## What it prints

```python
import json

print(json.dumps({
    "sources": {
        "inbox": {
            "status": "ok",
            "fingerprint": "changes-when-the-content-changes",
            "item_count": 2,
            "summary": {"unread": ["Invoice 104", "Contract review"]},
            "urgent": ["2 invoices due today"],
        }
    },
    "library_mirrors": [],
}))
```

- `sources`: any names you like. `summary` is free JSON and goes into the briefing prompt.
- `fingerprint`: when no source changed and nothing is urgent, the midday briefing is skipped.
- `urgent`: short lines worth an alert. Leave it out when there are none.
- `library_mirrors`: documents to copy into the Library, each with `source_path`, `title`, `kind`, `category`, `content_md` and `source_hash`.

Scheduled briefings run at about 08:15, 13:30 and 19:30, local time, and use your own model subscriptions.

# Script de sinais

O theONEBOT pode escrever um briefing de manhã, à tarde e à noite, sugerir Ideias e copiar seus relatórios para a Biblioteca. Para isso ele precisa de algo para ler: um script seu que imprime seus sinais em JSON. Sem ele, os três recursos ficam desligados e nenhum modelo é chamado para isso.

Para conectar, aponte `NEXUS_HARVESTER_SCRIPT` para o script e reinicie o daemon. O theONEBOT executa só esse arquivo, com `python3`, e não procura script em nenhum outro lugar. No app desktop, abra o app por um terminal em que a variável esteja definida.

O script tem 15 segundos para terminar e pode imprimir até 256 KB, no formato do exemplo acima. Os briefings automáticos saem por volta de 08h15, 13h30 e 19h30, no horário local, e usam as suas assinaturas de modelos.
