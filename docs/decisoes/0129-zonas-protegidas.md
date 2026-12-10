# 0129. Zonas protegidas no `rors verify`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0009](0009-servidor-mcp-do-projeto.md), [ADR 0110](0110-verify-impact.md), [docs/14 §14.7](../14-ia-nativa.md#zonas-protegidas-e-aprovação-humana)

## Contexto

A docs/14 §14.7 prevê `[ai.protected]` com caminhos (`paths`) e trechos (`patterns`) sensíveis: o agente pode propor mudanças neles, mas o `rors verify` falha com `RORS-AI-001` até existir aprovação humana, registrada pelo trailer `Approved-By:` e pela revisão do PR. Autenticação, policies, configuração de segurança e isenções como `skip_authz` são o que um agente não deveria mudar sozinho.

## Decisão

1. **`ai.protected.paths` (globs) e `ai.protected.patterns` (trechos),** lidos só do `rors.toml`. `**` atravessa pastas; `*` e `?` ficam num segmento. Um trecho vale quando aparece numa linha acrescentada (num arquivo novo, em qualquer linha).
2. **Com a seção presente, o `rors.toml` é sempre protegido:** sem isso, bastaria ao agente apagar a regra para passar.
3. **Etapa `protected` no `rors verify`,** que compara com a base: `--impact <ref>` quando dado, senão `RORS_VERIFY_BASE` (para o CI apontar o ramo de destino do PR), senão `HEAD`. Entram os arquivos mudados desde a base e os novos fora do Git.
4. **Aprovação:** a alteração conta como aprovada quando todos os commits de `base..HEAD` que mudam o arquivo têm `Approved-By:` com valor, e não há mudança dele fora de commit. Sem aprovação, a etapa falha com `RORS-AI-001`, também localmente; a saída lista cada arquivo com ✔ ou ✗ e o motivo.
5. **Sem a seção, nada muda,** e o `rors new` não a cria: a lista do que é sensível depende do projeto. Fora de um repositório Git, a etapa sai como `skipped`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aviso local e falha só no CI, como `authz` | A docs/14 pede que o agente pare até a aprovação; um aviso seria ignorado no meio de uma tarefa |
| Aprovação guardada num arquivo do projeto | O agente edita arquivos; o trailer fica no histórico, junto da revisão do PR |
| Zonas padrão no `rors new` | Cada projeto tem as próprias; um padrão errado ensinaria a contornar a etapa |

## Consequências

- **Positivas:**
  - mudanças em autenticação, autorização e segurança param no `verify` até alguém revisar.
- **Negativas e riscos:**
  - o trailer é texto: quem escreve o commit pode forjá-lo. A garantia real vem da revisão obrigatória do PR (CODEOWNERS); o `verify` torna a ausência de aprovação visível. Gerar o `CODEOWNERS` a partir das zonas segue planejado.
- **Migração e compatibilidade:**
  - nada muda sem a seção; a etapa `protected` entra no relatório do `verify --json` só quando ela existe.
