# 0188. O `rors check security` confere as regras que o boot recusaria

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0012](0012-protecoes-http-padrao.md), [ADR 0137](0137-check-security.md), [docs/09](../09-seguranca.md), [docs/17 §17.6](../17-configuracao-e-modularidade.md)

## Contexto

O [ADR 0137](0137-check-security.md) criou o `rors check security`, que lista as exceções de segurança sem compilar. As demais regras `RORS-SEC-0xx` só eram conferidas no boot, e a docs/09 marcava a conferência pelo comando como planejada. Duas delas dependem só da configuração versionada e do ambiente:

- `RORS-SEC-003`: uma proteção desligada (CSRF, cabeçalhos, CSP ou limite de requisições) sem motivo em `security.allow_insecure`;
- `RORS-SEC-006`: senhas abaixo do mínimo da OWASP.

Hoje esses erros só aparecem quando a aplicação sobe em `production`, depois do deploy, embora um `config/production.toml` errado já esteja no PR.

## Decisão

1. **A regra mora num lugar só.** `SecuritySection::strict_issue(env)` no `rors-core` devolve a primeira violação de `RORS-SEC-003` ou `RORS-SEC-006` para o ambiente, ou nada em `development` e `test`. O boot (`rors-web`) e o comando chamam a mesma função, com a mesma mensagem.
2. **O comando confere cada ambiente estrito:** `production` sempre, mais cada `config/<env>.toml` que não seja `default`, `development` ou `test`.
   - A configuração é montada como no boot (`rors.toml`, `config/default.toml` e `config/<env>.toml`), mas sem as variáveis de ambiente.
   - As credenciais nunca são lidas.
   - Uma violação vira um erro `[RORS-SEC-003] ambiente \`staging\`: …`, e o comando sai com `1`, como já fazia com a isenção de CSRF sem motivo.
3. **Configuração inválida é ignorada pelo comando:** a etapa `config` do `rors verify` já aponta o erro.
4. **Fora deste incremento:** as regras que dependem do app compilado, como o `RORS-SEC-001` (action com sessão sob uma isenção de CSRF), continuam só no boot.

## Alternativas consideradas

- **Copiar as regras para o `rors-cli`:** duas cópias divergiriam, e o comando poderia aprovar o que o boot recusa.
- **Ler também as variáveis de ambiente:** o resultado mudaria com a máquina de quem roda o comando, e o boot já ignora motivos vindos do ambiente. O comando confere o que está versionado, e o boot continua conferindo o ambiente real.
- **Compilar o app e rodar o boot em `production`:** custa uma compilação e exige os serviços do ambiente, como o banco.

## Consequências

- **Positivas:** uma proteção desligada sem motivo para `production` aparece no PR, pelo `rors check security` ou pela ferramenta MCP `check`, e não só no deploy.
- **Negativas:** uma variável `RORS__SECURITY__…` do deploy que desligue uma proteção só é pega no boot.
