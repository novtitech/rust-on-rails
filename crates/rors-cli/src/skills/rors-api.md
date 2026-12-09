---
name: rors-api
description: Endpoint JSON para terceiros num projeto Rust on Rails - gera a API versionada de um Record com rors g api, autoriza pela policy da fatia, aceita tokens de API e mantém o contrato (OpenAPI e testes). Use para expor dados a outros sistemas ou a um app móvel.
---

# API para terceiros no RoRs

Uma API pública é um contrato: depois de publicada, mudar o formato quebra quem a usa. Planeje a versão e o formato antes de gerar.

## 1. O Record vem antes

`rors g api` parte de um Record que já existe, com o changeset `<Record>Form`. Sem ele, crie primeiro com `rors g model` (ou siga a `rors-crud`).

## 2. Gere a API

```bash
rors g api Product --version v1 --dry-run     # MCP: generate { kind: "api", name: "Product", version: "v1" }
rors g api Product --version v1
```

O gerador cria:

- `src/features/<fatia>/api/v1/<tabela>.rs`, com o `ProductResource` (o formato público, separado do Record) e as cinco actions em `/api/v1/<tabela>`;
- as escritas protegidas pela policy `manage_<record>` da fatia;
- o teste `tests/api_v1_<tabela>.rs`.

A lista é paginada por cursor: `?cursor=` (o `next_cursor` da página anterior) e `?limit=` (padrão 20). Enquanto houver página seguinte, a resposta traz o endereço dela em `Link: <…&cursor=…>; rel="next"` (o extrator `PageLinks`).

## 3. Acesso

- Para clientes que não usam a sessão do navegador, rode antes `rors g api-tokens` (MCP: `generate { kind: "api_tokens" }`). As actions com login passam a aceitar `Authorization: Bearer rors_pat_…`.
- Negue por padrão: toda action que altera estado ou lê dados de outra pessoa passa pela policy e verifica o dono do registro, não só o login. Políticas e autenticação são zona sensível: peça revisão humana.
- Nunca devolva o Record direto. Exponha só os campos do `Resource`: um campo novo no banco não pode vazar pela API.

## 4. Contrato estável

- Acrescentar um campo opcional é compatível. Renomear, remover ou mudar o tipo de um campo não é: crie a próxima versão (`--version v2`) e mantenha a `v1` até os clientes migrarem.
- Corpos de entrada com `deny_unknown_fields`, validados no changeset. Os erros saem em `application/problem+json`, com código estável.
- `rors contracts` grava o `openapi.json`, e o app o serve em `/api/openapi.json` em `development` e `test`. O `///` de cada action vira o `summary`: escreva-o para quem consome a API.

## 5. Teste

O teste gerado cobre as cinco actions. Acrescente:

- o acesso negado: sem login, com o token de outra pessoa e com um token vencido;
- a validação: corpo inválido devolve `422` com o campo;
- a paginação: o `next_cursor` leva à página seguinte sem repetir itens.

## 6. Pronto

```bash
rors contracts
rors test --slice <fatia>
rors verify --impact
```
