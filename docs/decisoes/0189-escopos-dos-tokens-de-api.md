# 0189. Escopos dos tokens de API (`read` e `write`)

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0044](0044-generate-api.md), [ADR 0073](0073-tokens-de-api.md), [docs/09](../09-seguranca.md), [docs/07](../07-cli.md)

## Contexto

O [ADR 0073](0073-tokens-de-api.md) criou os tokens de API pessoais do `rors g api-tokens`, e a docs/09 marcava os escopos por token como planejados. Sem escopo, todo token pode tudo o que a conta pode. Um token criado para um painel de leitura ou uma integração de relatórios, se vazar, também apaga e altera dados. O menor privilégio ([OWASP ASVS V8](https://github.com/OWASP/ASVS/tree/master/5.0/en)) pede que o token tenha só o que o uso exige.

## Decisão

1. **Cada token ganha um escopo** (`ApiScope`, gravado como texto na coluna `scope`):
   - `read` só passa nas actions de leitura;
   - `write` passa nas de leitura e nas de escrita.

   A criação aceita `"scope": "read" | "write"`. **O padrão é `read`**: escrever exige pedir. Um escopo desconhecido é `422`.
2. **`current_api_user(&ctx, &session, token, needs)`** recebe o escopo que a action exige. Um token `read` numa action que pede `ApiScope::Write` é `403`, com a mensagem que diz como criar um token `write`. A sessão do navegador não tem escopo e continua passando.
3. **O `rors g api` escolhe o escopo pela action:** `ApiScope::Read` nas actions `GET` e `ApiScope::Write` nas demais. O teste gerado cria um token `write` para a escrita e confere o `403` de um token `read`.
4. **Só o código gerado muda.** Os tokens são código do projeto, gerado uma vez:
   - projetos que já rodaram o `rors g api-tokens` continuam com o código antigo, sem escopo;
   - para adotá-lo, aplique a coluna e a mudança à mão, seguindo o template.
5. **Fora deste incremento:** escopos por recurso ou por action (`products:write`; chegaram nos ADRs 0208 e 0386) e a troca do escopo de um token existente. Para trocar o escopo, apague o token e crie outro.

## Alternativas consideradas

- **Padrão `write`:** manteria o comportamento antigo para quem não informa o escopo, mas todo token novo teria o maior privilégio sem ninguém decidir isso.
- **Escopo exigido na criação, sem padrão:** força a decisão, mas quebra todo cliente que cria tokens sem o campo. `read` como padrão é seguro e não quebra a leitura.
- **Decidir pelo método HTTP dentro do `current_api_user`:** a função não vê a requisição, e uma action `POST` que só consulta (uma busca com corpo) precisaria de exceção. A action declara o que exige.

## Consequências

- **Positivas:** um token vazado de uma integração de leitura não altera dados, e a escolha fica visível no código de cada action.
- **Negativas:** a migration ganha uma coluna, e a assinatura de `current_api_user` muda no código gerado. As APIs geradas antes do `api-tokens` precisam da troca à mão, como já era.
