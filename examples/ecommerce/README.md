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
