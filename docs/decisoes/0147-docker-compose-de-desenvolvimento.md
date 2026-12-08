# ADR 0147: `rors generate compose`, o `docker-compose.yml` de desenvolvimento

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/11 §11.4 prevê o `deploy/docker-compose.yml` para desenvolvimento, com PostgreSQL, Redis (opcional), Mailpit e a stack de observabilidade, e o MVP lista Docker no deploy. Um projeto criado com `rors new --db postgres` aponta `config/development.toml` para `postgres://localhost/<app>_development` e pede usuário e senha por `PGUSER` e `PGPASSWORD`, mas não diz como subir esse PostgreSQL. O mailer aceita `tls = "none"` só em development e test, justamente para um servidor local como o Mailpit, mas ninguém o configura. A regra de segurança do projeto proíbe credenciais padrão, e um compose típico traz `POSTGRES_PASSWORD: postgres`.

## Decisão

- **`rors generate compose [--dry-run] [--json]`** cria `deploy/docker-compose.yml`. Se o arquivo já existe, nada é gravado.
- **Serviços:**
  - **`mailpit`**, sempre, com `axllent/mailpit:v1.34`: SMTP em `127.0.0.1:1025` e interface em `127.0.0.1:8025`. O cabeçalho do arquivo mostra as linhas de `config/development.toml` que levam o mailer até ele (`delivery = "smtp"`, `host`, `port = 1025`, `tls = "none"`). O gerador não muda a configuração: a entrega `file` e o painel `/_rors/mail` continuam o padrão.
  - **`postgres`**, com `postgres:17-alpine`, quando `config/development.toml` aponta para um PostgreSQL em `localhost` ou `127.0.0.1`. O banco (`POSTGRES_DB`) é o da URL, há um volume nomeado e um `healthcheck` com `pg_isready`.
- **Sem credencial padrão:** `POSTGRES_USER` e `POSTGRES_PASSWORD` vêm de `${PGUSER:?…}` e `${PGPASSWORD:?…}`. Sem as variáveis no shell, o compose se recusa a subir. São as mesmas que o app e o `psql` já leem (ADR 0053), então a URL de desenvolvimento continua sem segredo. Uma `database.url` de desenvolvimento com usuário ou senha faz o gerador recusar, pedindo para tirá-los da URL.
- **Só no loopback:** toda porta publicada é `127.0.0.1:<porta>`, nunca `0.0.0.0`.
- **Versões fixadas** na tag, conferidas no registro na data deste ADR. Atualizá-las é uma mudança no gerador, com teste.
- O nome do banco vai sem escape para o YAML, então só aceita letras, dígitos, `_` e `-`; outro nome faz o gerador recusar.

## Alternativas consideradas

- **`POSTGRES_HOST_AUTH_METHOD: trust`:** dispensaria a senha, mas deixaria qualquer processo da máquina entrar no banco, e o hábito vazaria para outros ambientes. Ler `PGPASSWORD` do shell custa uma variável e segue o que o projeto gerado já recomenda.
- **Senha fixa de desenvolvimento no arquivo:** é a credencial padrão que a regra de segurança proíbe, e o arquivo é versionado.
- **Redis e a stack de observabilidade:** ainda não há `rors-kv` nem exportação OTLP. Um serviço que o app não usa só consome memória e confunde. Eles entram quando o framework tiver o que ligar a eles.
- **Ligar o Mailpit na configuração automaticamente:** trocaria a entrega `file`, que funciona sem Docker e alimenta o painel e o `mail_preview` do MCP, por uma que depende do contêiner no ar.

## Consequências

- `export PGUSER=… PGPASSWORD=…` e `docker compose -f deploy/docker-compose.yml up -d` sobem o banco que `config/development.toml` espera. Depois, o `rors db setup` funciona como está.
- A porta 5432 do host fica ocupada pelo contêiner. Quem já tem um PostgreSQL local muda a porta no arquivo e na URL.
- O `rors build --docker`, já entregue pelo ADR 0031, segue como está. Continuam planejados musl, multi-arch, SBOM e assinatura.
