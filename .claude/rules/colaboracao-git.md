# Colaboração e fluxo Git

Vale para toda sessão. Fonte: [CONTRIBUTING.md](../../CONTRIBUTING.md). Um hook (`.claude/hooks/proteger-git.sh`) bloqueia as violações mais graves; as demais dependem de você.

- **Nunca** faça commit ou push em `main` ou `develop`. Trabalhe em `feat/`, `fix/`, `docs/`, `refactor/`, `test/`, `chore/` ou `ci/` criada a partir de `develop` atualizada.
- `main` só recebe PR de `release/*` ou `hotfix/*`. Todo o resto vai para `develop`.
- Nunca use `--force`, `--no-verify`, `git reset --hard` em branch compartilhada nem reescreva commits já enviados.
- Commits em [Conventional Commits](https://www.conventionalcommits.org/pt-br/), descrição em pt-BR, no imperativo: `feat(cli): adiciona generate migration`. Um commit = uma mudança lógica.
- Commit feito com ajuda de IA leva `Co-Authored-By:`; a pessoa que abre o PR responde pelo conteúdo.
- Não faça merge de PR, não aprove PR e não altere proteção de branch, secrets ou configurações do repositório: isso é decisão humana.
- Antes de abrir PR: skill `verificando-pronto` verde e template de PR preenchido com evidências (comandos e resultados).
- Ao revisar trabalho de outra pessoa, comente fatos verificáveis (arquivo:linha, comportamento, teste que falha), nunca a pessoa.
- Arquivos sob `.claude/`, `.github/`, `deny.toml`, `AGENTS.md` e `CODEOWNERS` são de governança: mudanças neles exigem revisão de um mantenedor (CODEOWNERS) e justificativa no PR.
