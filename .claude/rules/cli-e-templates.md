---
paths:
  - "crates/rors-cli/**"
---
# CLI `rors` e templates de projeto

Os templates em `crates/rors-cli/src/templates.rs` viram o código **de todo projeto gerado**: um erro aqui se multiplica.

- Toda mudança em template exige teste de ponta a ponta: `cargo build -p rors-cli`, `rors new <tmp> --preset api`, `rors g slice ...`, `rors verify` dentro do projeto gerado. Cite o resultado no PR.
- Geradores **nunca sobrescrevem** arquivos existentes (`write_new`) e são idempotentes ao atualizar `mod.rs`.
- Marcadores `__NOME__` precisam ser todos substituídos; o teste de `generate.rs` verifica cada marcador.
- Mensagens da CLI em pt-BR, dizendo o que aconteceu e o próximo passo. Erros saem com `✗` e código de saída diferente de zero.
- Toda saída que agentes consomem tem modo `--json` estável; mudar o formato JSON é mudança incompatível.
- O `AGENTS.md` gerado é contrato com agentes de IA: mudanças nele seguem a mesma revisão de API pública.
- Projeto gerado deve passar em `rors verify` sem nenhuma edição manual.
