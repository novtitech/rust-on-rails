---
paths:
  - ".github/**"
---
# GitHub Actions e automação do repositório

- `permissions:` mínimas declaradas no topo de cada workflow (padrão `contents: read`); escopos de escrita só no job que precisa.
- Ações de terceiros fixadas por **versão maior verificada** (ou SHA completo nas que publicam artefatos ou tocam secrets). Nada de `@master`/`@main`, exceto quando o mantenedor oficial não publica tags (documente no comentário).
- Nunca interpole `${{ github.event.* }}` controlado por usuário (título, corpo, nome de branch) diretamente em `run:`; passe por `env:` e use a variável entre aspas.
- Evite `pull_request_target`. Se for indispensável, nunca faça checkout nem execute código do PR nele.
- Secrets só em jobs que não rodam código de forks. Workflows de IA (`claude-*.yml`) só rodam para autores com permissão de escrita.
- Nomes de jobs são contrato: a proteção da `main` exige checks pelo nome. Renomear um job exige atualizar a proteção (avise os mantenedores no PR).
- Toda mudança em `.github/workflows/` passa pelo `zizmor` (job do workflow de segurança).
