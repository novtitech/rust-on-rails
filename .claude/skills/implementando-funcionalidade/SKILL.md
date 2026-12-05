---
name: implementando-funcionalidade
description: Conduz a implementação de uma funcionalidade ou correção no framework Rust on Rails do entendimento ao PR, com teste antes do código, contratos públicos (códigos de erro, chaves de configuração, API) e documentação no mesmo PR. Use ao implementar issues, novos recursos dos crates rors-* ou correções de bug.
argument-hint: "<issue ou descrição>"
---

# Implementando funcionalidade

Siga as fases em ordem. Não pule para o código antes da fase 3.

## Fase 1: Entender

- Leia a issue e os documentos de `docs/` relacionados (o design já pode ter decidido a forma).
- Localize o código afetado. Para buscas amplas, delegue a um subagente de exploração e peça só as conclusões.
- Se a mudança altera API pública, convenções ou formato de configuração e não há ADR/RFC, **pare** e proponha uma ADR (skill `registrando-decisao`) antes de implementar.

## Fase 2: Planejar

Escreva um plano curto com: arquivos a mudar, contratos afetados (tabela abaixo), testes a escrever e o que **não** será feito. Peça confirmação ao usuário quando houver mais de uma abordagem razoável.

| Contrato | Onde | Regra |
|----------|------|-------|
| Código de erro | `crates/*/src/**` | `RORS-<ÁREA>-<NNN>` novo e único; mensagem diz como corrigir |
| Chave de configuração | `KEY_DOCS` em `crates/rors-core/src/config.rs` | Descrição, tipo, padrão, recarregável, versão; padrão seguro; pode ser desligada |
| API pública | `crates/rors/src/lib.rs`, `prelude` | Doc comment com exemplo; sem expor tipos de dependências sem necessidade |
| Saída `--json` / problem+json | CLI, `rors-web` | Mudança de formato é incompatível |
| Template de projeto | `crates/rors-cli/src/templates.rs` | Projeto gerado passa em `rors verify` |

## Fase 3: Teste primeiro

- Escreva o teste que expressa o comportamento (ou reproduz o bug) e **veja-o falhar** pelo motivo certo.
- Comportamento observável de ponta a ponta vai para `examples/hello/tests/`; lógica isolada, para teste unitário no módulo.

## Fase 4: Implementar

- Menor mudança que faz o teste passar, respeitando as rules carregadas para os arquivos editados.
- Sem `unwrap`/`expect`/`panic!` em caminho de requisição; erros viram `AppError` com código.
- Nada de `todo!`, `dbg!` ou código comentado no PR.

## Fase 5: Revisar e verificar

1. Rode a skill `verificando-pronto`.
2. Peça revisão independente aos agentes pertinentes, em paralelo: `revisor-rust` sempre; `auditor-seguranca` se tocar entrada externa, autenticação, criptografia, config ou dependências; `guardiao-arquitetura` se tocar API pública ou estrutura; `engenheiro-testes` para lacunas de teste.
3. Corrija os achados com confiança alta; registre no PR os que decidiu não corrigir e por quê.

## Fase 6: Documentar e entregar

- Atualize `docs/` e, se aplicável, `docs/13-roadmap.md` (estado da implementação).
- Commit em Conventional Commits numa branch a partir de `develop`; PR para `develop` com o template preenchido e as evidências da verificação.
