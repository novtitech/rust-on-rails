---
name: rors-crud
description: Cria um cadastro com banco num projeto Rust on Rails (migration, Record, changeset, actions, páginas e testes) com rors generate scaffold, resource ou model. Use para CRUDs e tabelas novas sem regra de negócio complexa.
---

# Cadastro (CRUD) no RoRs

## 1. Simule antes de gravar

```bash
rors generate resource Product name:string:uniq price_cents:integer category:references --dry-run
```

Pela ferramenta MCP `generate`, a simulação é o padrão (`{"kind": "resource", "name": "Product", "fields": [...]}`) e devolve o conteúdo de cada arquivo. Gravar exige `apply: true` e o perfil `develop`.

- `scaffold` (preset `fullstack`): o mesmo do `resource`, com as 7 actions REST, as páginas `Index`, `Show`, `New` e `Edit` em `web/src/pages/<tabela>/`, o formulário em `web/src/components/<tabela>/`, a policy `manage_<record>` em `policies.rs` e o teste HTTP. Depois de gravar, rode `rors db migrate` e `rors contracts`.
- `api` (Record existente): `api/<versão>/<tabela>.rs` na fatia, com o `<Record>Resource` (tire os campos internos), as 5 actions em `/api/v1/<tabela>`, a policy da fatia e o teste HTTP.
- `resource`: migration, Record, changeset, as 5 actions JSON (`index`, `show`, `create`, `update`, `delete`) e o teste HTTP.
- `model`: só migration, Record, changeset e teste de persistência (sem rotas).
- `migration`: só a migration (veja a skill `rors-migration`).

## 2. Campos

`nome:tipo[:modificador…]`. Tipos: `string`, `text`, `integer`, `bigint`, `float`, `boolean`, `date`, `datetime`, `binary`, `references`. Modificadores: `null` (aceita NULL e vira `Option`), `uniq` (único), `index`.

`category:references` cria `category_id`, a chave estrangeira, o índice e o `belongs_to(Category)`. O Record `Category` já precisa existir.

Não crie abstrações (repositórios, serviços) para um CRUD: o Record e o changeset bastam.

## 3. Aplique e confira

```bash
rors generate resource Product name:string:uniq price_cents:integer
rors db migrate        # MCP: db_migrate; regenera db/schema.rs
rors verify
```

## 4. Ajustes comuns

- **Validação:** no changeset gerado (`#[validate(not_blank, length(max = 255))]`). Valor duplicado em coluna única vira `422` com o erro no campo (`RORS-VAL-001`).
- **Listagem:** a action `index` pagina com `?page=` e `?per_page=`. Filtros usam o query builder (`Product::query().filter(products::price_cents.gt(0))`).
- **Rotas públicas:** as actions do `resource` não têm autorização; chame `authorize!(sua_policy(..))?;` nas que alteram dados (`rors check authz` lista as que faltam).
- **Policy do `scaffold`:** a `manage_<record>` gerada só libera escrita num build de depuração em `development` ou `test`. Escreva a regra (dono ou papel, com `current_user` do `rors generate auth`) e troque o motivo `<record>_policy_not_written`; o `rors verify` avisa enquanto ele estiver lá. As leituras continuam públicas: proteja-as também se o Record tiver dados de terceiros. Com `--owner`, a regra do dono já vem escrita: a `<Record>Policy` com `scope` filtra a lista e as leituras por id (`Record::query().scoped::<RecordPolicy>(&user).find(id, &db)`), e o registro de outro usuário responde `404`. Para ler um registro de outra pessoa por id numa action nova, use esse mesmo escopo, nunca `Record::find(id)` sozinho.

## 5. Testes

O teste gerado em `tests/<plural>.rs` cobre o ciclo completo e a validação. Acrescente casos para cada regra que você adicionar, com status e `code` do problem+json.
