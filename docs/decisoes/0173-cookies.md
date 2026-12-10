# 0173. `Cookies` e `Cookie` com padrões seguros

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0018](0018-sessoes-e-token-csrf.md), [docs/08 §8.3](../08-sistema-web.md), [docs/09 §9.3](../09-seguranca.md)

## Contexto

A tabela de extratores da docs/08 prevê o `Cookies`, e a docs/09 promete `SameSite=Lax`, `Secure`, `HttpOnly` e o prefixo `__Host-` por padrão. Só a sessão e o token contra CSRF seguiam essa regra. Uma action que quisesse gravar uma preferência montava o `Set-Cookie` à mão. Os erros comuns aí são esquecer os atributos, concatenar no cabeçalho um valor com `;` ou CR/LF, ou ler um cookie sem prefixo, que um subdomínio pode ter gravado.

## Decisão

1. **`rors::Cookie`**, para gravar:
   - `Cookie::new(nome, valor)?` grava `__Host-<nome>=<valor>; Path=/; Secure; HttpOnly; SameSite=Lax` e dura até o navegador fechar;
   - o prefixo `__Host-` é obrigatório. Com ele, o navegador só aceita o cookie com `Secure`, `Path=/` e sem `Domain`;
   - o nome tem de 1 a 64 letras ASCII, dígitos, `_` ou `-`;
   - o valor é codificado com `%XX` fora dos `cookie-octet` da RFC 6265, e o resultado tem no máximo 3 KiB;
   - nome inválido ou valor grande dá `500` (`RORS-WEB-500`): é erro do código, não do cliente;
   - ajustes: `.max_age(Duration)` e `.same_site_strict()`. Para tirar o `HttpOnly`, o nome é explícito: `.readable_by_scripts()`;
   - `Cookie::removal(nome)?` apaga o cookie com `Max-Age=0`;
   - entra na resposta como parte (`IntoResponseParts`), por exemplo `(Cookie, NoContent)`, e acrescenta um `Set-Cookie`.
2. **`rors::Cookies`**, para ler:
   - `get(nome)` lê só `__Host-<nome>`, já decodificado. Um `nome` sem prefixo, que pode ter sido forjado, é ignorado;
   - `get_unprefixed(nome)` lê cookies de terceiros, com o aviso de não confiar neles;
   - lê no máximo 64 cookies por requisição;
   - nunca recusa a requisição.
3. **Sem `Domain` nem `Path` configuráveis:** o `__Host-` os proíbe. Quem precisar de outro escopo monta o cabeçalho à mão, fora da forma óbvia.
4. **Sem cookie assinado ou cifrado neste incremento:** dado que precisa de integridade vai para a sessão ([ADR 0018](0018-sessoes-e-token-csrf.md)).
5. **No exemplo:** `GET`, `PUT` e `DELETE /tema` (`home.theme`, `home.set_theme`, `home.clear_theme`) no `hello`.

## Alternativas consideradas

- **Reexportar a crate `cookie`:** seria uma dependência nova (decisão humana) e manteria os padrões inseguros dela (`Cookie::new` sem `Secure`).
- **Prefixo opcional:** o caminho mais curto seria também o inseguro.

## Consequências

- **Positivas:** a forma óbvia de gravar um cookie é a segura. Um valor com `;` ou quebra de linha não injeta atributos nem cabeçalhos.
- **Negativas:** sem `Domain`, não dá para compartilhar o cookie entre subdomínios, e isso é proposital. Um cookie de terceiros precisa do `get_unprefixed`.
