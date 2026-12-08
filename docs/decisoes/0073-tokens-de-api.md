# 0073. Tokens de API pessoais: `BearerToken` e `rors generate api-tokens`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0018](0018-sessoes-e-token-csrf.md), [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0024](0024-redefinicao-de-senha.md), [ADR 0044](0044-generate-api.md), [ADR 0071](0071-scaffold-com-dono.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest), [docs/09](../09-seguranca.md)

## Contexto

As APIs geradas pelo `rors g api` exigem login pela sessão de navegador, que depende de cookie. Um script, uma integração ou um aplicativo não tem esse cookie. O docs/07 prevê autenticação por token de API, e o ADR 0044 deixou o token como próximo passo.

Um token de API é uma credencial de longa duração. Os erros comuns são guardá-lo em claro no banco, mostrá-lo de novo, deixá-lo valer para sempre e permitir que um token crie outros tokens.

## Decisão

1. **`rors::BearerToken`** (no `rors-web` e no prelude) lê `Authorization: Bearer <token>` (RFC 6750).
   - Como `Option<BearerToken>`, é `None` sem o cabeçalho ou com outro esquema (`Basic`), e a action decide se aceita a sessão. Sem o `Option`, a falta do token é `401`.
   - Um `Bearer` vazio, acima de 512 bytes (`MAX_BEARER_TOKEN_BYTES`) ou com caracteres fora do `b64token` é `401` (`RORS-WEB-401`), sem chegar ao banco.
   - Todo `401` do token leva `WWW-Authenticate: Bearer`; para isso, `AppError` ganha `with_www_authenticate`.
   - O token nunca aparece em `Debug` e é zerado da memória ao sair de escopo (`zeroize`).
2. **`rors g api-tokens`** (e `kind: "api_tokens"` no MCP) exige `rors g auth` e gera, na fatia `accounts`:
   - a tabela `api_tokens`, com o dono (`ON DELETE CASCADE`), o nome, só o SHA-256 do token (único), a versão da senha na criação, o vencimento e o último uso;
   - `POST /api_tokens`: cria um token para quem está logado **pela sessão** e o devolve uma vez só. O token é `rors_pat_` mais 256 bits aleatórios em hexadecimal (`OneTimeToken`); o prefixo ajuda a varredura de segredos a reconhecê-lo. O vencimento é obrigatório: 90 dias por padrão, de 1 a 365. A resposta leva `Cache-Control: no-store`. São no máximo 25 tokens por conta; antes da contagem, os vencidos e os anteriores à última troca de senha são apagados. Contagem e inclusão não são atômicas: pedidos simultâneos podem passar um pouco do limite, que protege contra acúmulo, não contra abuso;
   - `GET /api_tokens` lista os tokens da conta, sem segredo nem hash, e `DELETE /api_tokens/{id}` apaga um deles. O de outra conta é `404`;
   - `GET /api_tokens/current`: os dados do token usado na requisição;
   - `current_api_user(&ctx, &session, token)`, que aceita o token ou, sem ele, a sessão. Um token desconhecido, vencido, apagado ou criado antes da última troca de senha é `401`, sem tentar a sessão. O `last_used_at` é gravado no máximo a cada 5 minutos, conferido antes no registro já lido; ele é informativo, e uma falha ao gravá-lo não nega o acesso;
   - o teste `tests/api_tokens.rs`.
3. **Um token não gerencia tokens.** Criar, listar e apagar exigem a sessão. Quem obtém um token não consegue criar outro que sobreviva à revogação do primeiro.
4. **Trocar a senha invalida os tokens.** É o mesmo critério das sessões (ADR 0020): quem troca a senha depois de um vazamento corta todo acesso de uma vez.
5. **As APIs geradas aceitam o token.** Com `current_api_user` na fatia `accounts`, o `rors g api` gera as actions com login usando `Option<BearerToken>` e `current_api_user`, com e sem dono, e um teste que usa um token de verdade. APIs geradas antes continuam só com a sessão; o aviso da CLI diz como trocar. As páginas do `scaffold` continuam só com a sessão.
6. **CSRF.** Um pedido só com o token, sem cookie, continua isento da proteção contra CSRF (ADR 0012): o navegador não envia o cabeçalho sozinho. Um pedido com token **e** cookie continua verificado.

## Alternativas

| Alternativa | Por que não |
|-------------|-------------|
| JWT assinado | Não se revoga sem uma lista no banco, que é o que esta tabela já é; exige gestão de chaves e abre a porta para erros conhecidos (`alg`, validade longa) |
| Guardar o token com Argon2id | O token tem 256 bits aleatórios: força bruta é inviável, e o SHA-256 permite procurá-lo por índice; o Argon2id custaria caro a cada requisição |
| Token que não vence | Uma credencial esquecida numa máquina antiga valeria para sempre |
| Middleware que autentica toda a árvore `/api` | Esconderia de onde vem o usuário; a chamada explícita na action segue o `current_user` e o `rors check authz` |
| Escopos por token (`read`, `write`) | Precisa de um modelo de permissões que ainda não existe; fica planejado junto com o RBAC (docs/09) |

## Consequências

- Integrações chamam as APIs geradas com `Authorization: Bearer`, sem cookie.
- A revisão de segurança do incremento não encontrou falha explorável; os três ajustes que apontou (gravação do último uso só quando vencida e sem negar acesso, `no-store` na criação e limpeza dos tokens que não valem antes do limite) estão acima.
- O banco nunca tem um token utilizável, e cada token tem dono, nome, vencimento e último uso visíveis para a pessoa.
- O limite de requisições por token veio no [ADR 0151](0151-rate-limit-por-token.md) (`key = ["token"]`). Continuam planejados: escopos por token, a página de gerenciamento no frontend e OAuth.
