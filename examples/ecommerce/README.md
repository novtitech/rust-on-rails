# Ecommerce

Aplicação criada com [Rust on Rails](https://github.com/novtitech/rust-on-rails) (preset `fullstack`).

```bash
rors server          # sobe em http://localhost:3000
rors routes          # lista as rotas
rors verify          # formatação, lint, testes e configuração
rors db setup        # cria o banco, aplica as migrations e grava os seeds
rors db migrate      # aplica as migrations de db/migrations
rors g resource Product name:string price_cents:integer   # tabela, Record, actions e testes
# produção: defina RORS_ENV=production e RORS__DATABASE__URL (sem RORS_ENV, roda em development)
cd web && npm install && npm run dev   # Vite (React + Tailwind), ao lado do rors server
rors contracts       # regenera web/src/generated (tipos das props e rotas)
```

## Imagem Docker dentro deste repositório

O `Dockerfile` foi gerado por `rors generate dockerfile` e serve para um projeto sozinho. Este
exemplo depende de `path = "../../crates/rors"` e do `Cargo.lock` da raiz do workspace, então a
imagem é construída a partir da raiz do repositório com o `Dockerfile.repo` (ADR 0066, lacuna 6):

```bash
docker build -f examples/ecommerce/Dockerfile.repo -t ecommerce .
docker run --rm -e RORS__DATABASE__URL=... ecommerce db migrate
docker run --rm -p 3000:3000 --read-only -e RORS__DATABASE__URL=... ecommerce
```

O `Dockerfile.repo.dockerignore` deixa fora do contexto segredos (`.env`, chaves, credenciais),
bancos SQLite, `target/`, `node_modules/`, `.git`, `.rors` e `.claude`. Em `production`, o app
também exige `mailer.from`, o SMTP (`mailer.delivery = "smtp"`, `mailer.smtp.host`) e `app.url`,
por variável de ambiente `RORS__…`.
