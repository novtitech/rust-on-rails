# 0313. O deploy recusa um build com mudanças não commitadas

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0033](0033-deploy-onprem.md), [ADR 0247](0247-commit-no-binario.md), [ADR 0299](0299-build-com-mudancas-nas-metricas.md)

## Contexto

O `rors build` grava `"dirty": true` no `build-manifest.json` quando a árvore tem mudanças não commitadas, e o binário publica a marca no `/metrics` (ADR 0299) e nos logs (ADR 0303). O `rors deploy onprem` publicava esse pacote como qualquer outro. Em produção, o `commit` do `/metrics` e dos logs apontava para um código diferente do que roda, e ninguém conseguia reproduzir a release a partir do repositório. O ADR 0299 deixou de fora recusar esse deploy.

## Decisão

1. **O `rors deploy onprem` recusa um build marcado,** com a mensagem que diz como seguir:

   ```text
   ✗ o projeto tem mudanças não commitadas, e o commit no /metrics e nos logs não descreveria o código publicado: faça o commit (ou o `git stash`) e rode de novo, ou aceite com --allow-dirty
   ```

2. **A conferência acontece duas vezes:**
   - antes de compilar, pelo `git status` do projeto, para não gastar minutos num build que seria recusado;
   - no `build-manifest.json` do pacote, o que cobre o `--skip-build` com um pacote de um `rors build` antigo.
3. **`--allow-dirty` aceita o build marcado,** como no `cargo publish`. A marca continua no `/metrics` e nos logs.
4. **Fora de um repositório git, nada muda:** o build não tem commit nem marca (ADR 0299).
5. **O `--rollback` não confere nada:** ele volta para uma release que já está no servidor.
6. **O `AGENTS.md` gerado** diz, na linha do deploy por SSH, que um build com mudanças não commitadas é recusado e que o `--allow-dirty` aceita.
7. **Fora deste incremento:**
   - a mesma recusa no `rors build --docker` e no `rors deploy k8s`, que não publicam o pacote;
   - uma chave em `config/deploy.toml` para aceitar sempre.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só um aviso | Um aviso no meio da saída do deploy passa despercebido; o padrão seguro é recusar, e a opção existe para quem decide aceitar |
| Conferir só o manifesto | Com o build dentro do deploy, a recusa viria depois de minutos de compilação |
| Conferir só o `git status` | Não pega o `--skip-build` com um pacote marcado feito antes de um commit |

## Consequências

- **Positivas:**
  - o `commit` do `/metrics` e dos logs de produção descreve o código que roda, salvo com `--allow-dirty`.
- **Negativas:**
  - quem fazia deploy com mudanças não commitadas precisa do `--allow-dirty` ou de um commit; o `Cargo.lock` não versionado conta como mudança.

## Verificação

- **Teste unitário** (`rors-cli/src/onprem.rs`): `a_dirty_build_is_refused_unless_allowed` confere a recusa, a passagem com `--allow-dirty` e de um build limpo, e a mensagem com o próximo passo.
- **Num projeto gerado**, num repositório git com `config/deploy.toml` não commitado e um host fictício (`203.0.113.10`, rede de documentação):
  - `rors deploy onprem` recusou antes de compilar, com a mensagem acima;
  - depois de um `rors build --skip-verify`, cujo manifesto saiu com `"dirty": true`, `rors deploy onprem --skip-build` recusou com `o pacote do \`rors build\` tem mudanças não commitadas…`;
  - `rors deploy onprem --skip-build --allow-dirty` seguiu e parou no `ssh` (`Connection timed out`), como esperado sem servidor.
- **O `AGENTS.md` gerado** cita a recusa e o `--allow-dirty` na linha do deploy por SSH; um projeto novo (`rors new --preset api`) passou no `rors verify`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - a conferência desligada;
  - o `--allow-dirty` ignorado;
  - a mensagem sem o próximo passo.
