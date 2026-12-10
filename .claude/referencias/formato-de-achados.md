# Formato comum de achados (referência dos agentes revisores)

Este arquivo não é um agente: é o contrato de saída que todos os revisores seguem, para que a skill `revisando-pr` consiga consolidar os resultados.

## Escala

| Severidade | Significado | Ação |
|------------|-------------|------|
| **Crítica** | Vulnerabilidade explorável, perda de dados, quebra de build/CI, violação de contrato público sem migração | Bloqueia o merge (com a evidência exigida; ver abaixo) |
| **Alta** | Bug provável em uso real, pânico alcançável por entrada externa, teste ausente para comportamento novo | Corrigir antes do merge |
| **Média** | Fragilidade, desvio de convenção do projeto (rules), documentação desatualizada | Corrigir neste PR ou abrir issue |
| **Baixa** | Melhoria opcional | Só mencionar se o autor pedir |

**Confiança** (0–100): quão certo você está de que o problema é real e não falso positivo. Só reporte achados com confiança **≥ 80**. Antes de reportar, tente refutar o achado (leia o código ao redor, os testes e os chamadores).

## Evidência

Esta seção é a fonte única da regra de evidência: skills e agentes apontam para cá em vez de repeti-la. Um achado convincente não vale nada se não estiver provado, e cada um declara até onde chegou:

| Nível | O que é |
|-------|---------|
| 1. Afirmado | Só o texto do revisor |
| 2. Apontado | `arquivo:linha` real, ou a fonte da dependência na versão do `Cargo.lock` |
| 3. Demonstrado | Caminho de falha passo a passo, da entrada ao efeito, sem lacuna |
| 4. Executado | Teste ou script que chama o código real e falha mostrando o comportamento errado |
| 5. Reproduzido no app | Falha observada no app rodando (`examples/hello` ou projeto gerado) |

**Nível exigido:** Média e Baixa, 2. Crítica e Alta, 4; vale o nível 3 quando executar é inviável (ex.: precisa de PostgreSQL ou de rede), dizendo o motivo.

**Quem executa:** os revisores especialistas não editam arquivos. Eles reportam Crítica e Alta no nível 3 e propõem o teste de reprodução. O `validador-achados` é quem o executa, na worktree temporária descrita abaixo.

**Ausência** (teste, doc, entrada em `KEY_DOCS`, validação) se prova com a busca que não encontra nada, citando o comando (nível 2). Procure pelo comportamento, não só pelo nome do símbolo: o teste de `KEY_DOCS`, por exemplo, chama `Config::explain`.

### Destino de cada achado depois da validação

| Situação | Destino |
|----------|---------|
| Refutado, de qualquer severidade | Descartado (contado por revisor no relatório) |
| Nível exigido atingido | Tabela do relatório; Crítica bloqueia o merge |
| Crítica ou Alta não refutada, abaixo do nível exigido | "Não provado": não decide o veredito sozinha, mas o autor responde a cada uma no PR antes do merge |
| Média ou Baixa abaixo do nível 2 | Descartado |

### Como executar sem mexer na árvore do autor

A árvore do autor não é tocada: o teste vai numa worktree temporária, descartada no fim.

```bash
raiz=$(git rev-parse --show-toplevel)
wt=$(mktemp -d)/repro
git worktree add --detach "$wt" HEAD          # PR: git fetch origin pull/<n>/head e use FETCH_HEAD
git -C "$raiz" diff HEAD | git -C "$wt" apply --allow-empty  # leva as mudanças em arquivos rastreados; copie os arquivos novos à mão
# escreva o teste em "$wt" (ex.: crates/<crate>/tests/repro.rs) e rode reaproveitando o cache:
CARGO_TARGET_DIR="$raiz/target" cargo test --manifest-path "$wt/Cargo.toml" -p <crate> --test repro
git -C "$raiz" worktree remove --force "$wt"
```

Cole no achado o comando e as linhas da saída que mostram a falha.

## Não reporte

- O que `rustfmt`, `clippy` ou o compilador já pegam.
- Problemas pré-existentes em linhas que o diff não tocou (a não ser que o diff os torne alcançáveis).
- Preferências de estilo sem regra escrita em `.claude/rules/` ou `CONTRIBUTING.md`.
- Especulação sem caminho concreto de falha (nível 1).

## Saída

```markdown
## <nome do agente>: <escopo revisado>

| # | Severidade | Confiança | Evidência | Local | Achado | Sugestão |
|---|------------|-----------|-----------|-------|--------|----------|
| 1 | Alta | 90 | 4. Executado | crates/rors-web/src/app.rs:120 | … | … |

**Evidência do #1:** o comando e a saída que mostram a falha (nível 4–5), o caminho de falha passo a passo (nível 3) ou a regra violada com `arquivo:linha` (nível 2).

**Sem achados em:** <áreas verificadas e limpas>
**Não verificado:** <o que ficou fora e por quê>
```
