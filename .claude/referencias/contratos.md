# Contratos públicos (referência das skills)

Fonte única dos contratos que uma mudança pode afetar. A skill `implementando-funcionalidade` usa esta tabela para planejar; a `verificando-pronto`, para conferir antes de concluir. A coluna **Imposto por** diz o que falha sozinho quando o contrato é quebrado; onde não aparece teste, lint ou CI, nada falha sozinho e só uma pessoa ou um agente revisor pega o erro (candidato à skill `corrigindo-recorrencia`).

| Contrato | Onde | Regra | Imposto por | Como conferir |
|----------|------|-------|-------------|---------------|
| Código de erro | `crates/*/src/**` | `RORS-<ÁREA>-<NNN>` estável: código novo para erro novo, nunca reutilizado com outro significado nem renumerado; mensagem diz como corrigir | Revisão (`revisor-rust`) | `grep -rn "RORS-<ÁREA>-" crates docs` antes de escolher o número |
| Chave de configuração | `KEY_DOCS` em `crates/rors-core/src/config.rs` | Descrição, tipo, versão, `sensitive` e `reloadable`; padrão seguro; pode ser desligada | Teste `every_framework_key_is_documented` (chaves com valor padrão); padrão seguro e desligável: revisão (`auditor-seguranca`) | `cargo test -p rors-core every_framework_key_is_documented` e teste de origem/validação da chave |
| API pública | `pub` em `crates/rors*`, `crates/rors/src/lib.rs`, `prelude` | Doc comment com exemplo; sem expor tipos de dependências sem necessidade; `docs/` atualizado; incompatível marcada com `!` no commit | Lint `missing_debug_implementations`; o resto: revisão (`guardiao-arquitetura`) | Diff dos itens `pub` e dos reexports da fachada |
| Comportamento observável | HTTP, erros, config, boot | Teste que falharia sem a mudança, de ponta a ponta em `examples/hello/tests/` | Revisão (`engenheiro-testes`) | Rodar o teste sem a mudança e vê-lo falhar |
| Formato JSON de saída | `--json` da CLI, problem+json | Mudança de formato é incompatível | Revisão; skill `avaliando-impacto` | Testes que fixam os campos; consumidores fora do diff |
| Template de projeto | `crates/rors-cli/src/templates.rs` | Projeto gerado passa em `rors verify` | Manual: nada falha sozinho (regra 6 do `AGENTS.md`) | `rors new` num diretório temporário e `rors verify` nele |
