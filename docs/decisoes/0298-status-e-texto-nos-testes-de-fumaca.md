# 0298. Status e texto nos testes de fumaça

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0230](0230-testes-de-fumaca-no-deploy.md)

## Contexto

Os testes de fumaça do `rors deploy onprem` (ADR 0230) passam com qualquer resposta 2xx ou 3xx. Uma release com a sessão quebrada, que manda toda página para o login com `302`, passa. Uma página que responde `200` com a mensagem de erro do template no lugar da lista também passa. O ADR 0230 deixou de fora o conteúdo esperado da resposta.

## Decisão

1. **Cada entrada de `[onprem] smoke` aceita `GET <caminho> [<status>] [<texto>]`:**

   ```toml
   smoke = ["GET /up", "GET /products 200 Lista de produtos", "GET /status Tudo certo", "GET /login 302"]
   ```

   - depois do caminho, um número de três dígitos é o status exato, de 100 a 599. Só ele passa: um `302` não passa por um `200`, porque o `curl` não segue redirecionamentos;
   - o resto da entrada é um texto que o corpo precisa conter, numa comparação literal (`grep -qF`);
   - sem status, o texto vale com qualquer 2xx ou 3xx;
   - só com o caminho, o teste é o mesmo de antes, com o mesmo comando.
2. **O texto é conferido na leitura:** não vazio, sem espaço no começo nem no fim, sem caracteres de controle e com até 200 bytes. No script, vai entre aspas simples, com a aspa escapada.
3. **O corpo vai para um arquivo temporário** (`mktemp`), limitado a 1 MiB (`--max-filesize`), e é apagado no fim do teste e em cada falha.
4. **O aviso de falha diz o motivo:** `teste de fumaça falhou: GET /login 200 (status 302)` ou `… (sem o texto esperado)`.
5. **Fora deste incremento:**
   - outros métodos e corpo;
   - cabeçalhos esperados;
   - a observação do SLO por N minutos;
   - os testes nos alvos `k8s` e de nuvem.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Tabela por teste (`[[onprem.smoke]]` com `path`, `status`, `contains`) | Muda o formato que já existe; a lista de textos continua legível e cabe numa linha |
| Expressão regular no texto | Os metacaracteres viram armadilha numa linha de configuração; o literal cobre o caso de conferir uma palavra da página |
| Seguir redirecionamentos (`-L`) | O `302` para o login, que é o que o status existe para pegar, viraria o `200` da página de login |

## Consequências

- **Positivas:**
  - um redirecionamento inesperado ou uma página de erro com `200` reprova a release antes de ela receber tráfego;
  - os testes já configurados continuam iguais.
- **Negativas:**
  - um caminho cujo primeiro texto seja um número de três dígitos precisa do status antes (`GET /x 200 404 páginas`), senão o número vira o status.

## Verificação

- **Testes unitários** (`rors-cli/src/onprem.rs`):
  - `smoke_tests_can_require_an_exact_status_and_a_text_in_the_body` confere a leitura das formas novas e o script: o teste antigo igual, o status exato, a faixa 2xx/3xx sem status, o texto com aspa simples escapada e o corpo apagado em cada saída;
  - `smoke_entries_are_validated` recusa status fora da faixa, o texto vazio, com espaço sobrando ou com quebra de linha, e o caminho com tabulação.
- **Num shell de verdade,** contra um servidor HTTP local:
  - os quatro testes do exemplo acima passam (saída 0);
  - `GET /login 200` falha com `(status 302)`;
  - um texto que não está na página falha com `(sem o texto esperado)`;
  - `GET /nada 200` falha com `(status 404)`;
  - nenhum arquivo temporário fica para trás.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem a conferência do status exato;
  - sem o `grep` do texto;
  - com o status lido como texto;
  - sem a faixa 2xx/3xx;
  - sem a conferência do texto na leitura.
