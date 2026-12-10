# 0299. Build com mudanças não commitadas nas métricas

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10](../10-observabilidade.md), [ADR 0247](0247-commit-no-binario.md), [ADR 0248](0248-commit-na-imagem-docker.md)

## Contexto

O `rors build` passa o commit do git ao compilador, e o `/metrics` o publica no `rors_build_info` (ADR 0247). Um build feito com mudanças não commitadas sai com o mesmo commit de um build limpo, embora o binário não corresponda a ele. O `rors build` já sabe disso (`git status --porcelain`) e grava `"dirty": true` no `build-manifest.json`. O manifesto, porém, fica no servidor ao lado do binário e não aparece no `/metrics`, e o ADR 0247 deixou a marca de fora.

## Decisão

1. **O `rors build` passa `RORS_BUILD_DIRTY=1` ao `cargo build --release`** quando há commit e mudanças não commitadas. Fora disso (árvore limpa, ou fora de um repositório git), a variável é removida do ambiente do `cargo`, para que um valor herdado do shell não marque o binário.
2. **O `rors-web` lê a variável na compilação** (`option_env!`) e publica `dirty="true"` no `rors_build_info`, só com um commit válido e o valor exato `1`:

   ```text
   rors_build_info{version="0.4.0",app="gen297",env="development",service_version="0.1.0",commit="763c073aac0e63a1c859dac85ca56f46dae0ace7",dirty="true"} 1
   ```

   Um build limpo não tem o rótulo; a série fica como antes.
3. **A anotação "Deploys" dos dashboards não muda.** Ela agrupa por `service_version` e `commit`, e o rótulo novo não cria deploys a mais.
4. **Fora deste incremento:**
   - a marca na imagem do `rors build --docker`, que precisaria de outro `ARG` no `Dockerfile` gerado (chegou no [ADR 0308](0308-build-com-mudancas-na-imagem.md));
   - a marca nos logs, ao lado do `commit` (chegou no formato `json` no [ADR 0303](0303-build-com-mudancas-nos-logs.md));
   - recusar o deploy de um build marcado (chegou no `rors deploy onprem`, com `--allow-dirty`, no [ADR 0313](0313-deploy-recusa-build-com-mudancas.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `commit="<sha>-dirty"`, como o `git describe --dirty` | Quebra a regra de que o rótulo é um SHA (ADR 0247), e a anotação veria um commit novo |
| `dirty="false"` nos builds limpos | Muda a série de todo app que já existe; o rótulo só aparece quando há o que avisar |
| Recusar o `rors build` com mudanças não commitadas | Atrapalha o build local de quem testa antes de commitar; a marca avisa sem bloquear |

## Consequências

- **Positivas:**
  - um binário em produção que não saiu exatamente de um commit aparece no `/metrics` e pode virar alerta.
- **Negativas:**
  - trocar entre build limpo e com mudanças recompila o `rors-web` e o que depende dele, como a troca de commit (ADR 0247).

## Verificação

- **Testes unitários:**
  - `the_release_build_carries_the_commit_or_drops_an_inherited_one` (`rors-cli/src/release.rs`) confere a variável com commit e mudanças, e a remoção dela sem mudanças e fora do git;
  - `the_dirty_label_needs_a_valid_commit_and_the_mark` (`rors-web/src/metrics.rs`) confere o rótulo só com commit válido e `1`, e nada com `0`, `true`, vazio, sem commit ou com um commit inválido.
- **Num projeto gerado** (`rors new`, um commit, `README.md` alterado), o binário do `rors build` publicou a linha acima no `/metrics`. Com a árvore limpa, o `rors build` recompilou e publicou a mesma linha sem `dirty`, e o manifesto gravou `"dirty": false`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o rótulo sem conferir a marca;
  - o rótulo sem conferir o commit;
  - sem passar a variável;
  - sem remover a variável herdada.
