# 0077. Idioma da requisição por `?locale` e pela preferência na sessão

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0026](0026-i18n-fluent.md), [ADR 0018](0018-sessoes-e-token-csrf.md), [docs/08](../08-sistema-web.md#82-middleware), [docs/03](../03-arquitetura-interna.md)

## Contexto

O extrator `Locale` ([ADR 0026](0026-i18n-fluent.md)) escolhe o idioma só pelo `Accept-Language`. O docs/08 prevê a ordem `?locale`, usuário, `Accept-Language`, e o item 10 do ADR 0026 deixou de fora a escolha por `?locale` ou cookie. Sem isso, um seletor de idioma na página não tem como funcionar: o navegador sempre manda o mesmo cabeçalho.

## Decisão

1. **Ordem do extrator `Locale`:**
   1. o parâmetro de query `i18n.query_param` (padrão `locale`: `?locale=en`);
   2. a preferência gravada na sessão, na chave `i18n.session_key` (padrão `locale`);
   3. o `Accept-Language`, como antes;
   4. `i18n.default_locale`.
   Em cada passo vale a mesma busca de `ctx.i18n().locale(..)`: o idioma exato ou o mesmo idioma de outra região (`?locale=pt` acha `pt-BR`).
2. **Valor inválido passa para o próximo passo, nunca é erro.** Um idioma não carregado, vazio, com escape (`%`) ou com mais de 35 bytes é ignorado. A query é lida sem decodificar e só nos primeiros 32 pares `chave=valor`, com o primeiro `locale=` valendo.
3. **A preferência fica na sessão, não num cookie próprio.** `locale.remember(&session)` grava o identificador do idioma (`"en"`) na sessão; o app grava a escolha do usuário assim:
   ```rust
   ctx.i18n().locale(&form.locale).remember(&session)?;
   ```
   Como `remember` recebe um `Locale`, só um idioma carregado é gravado (um valor desconhecido vira o padrão). A sessão já tem cookie `HttpOnly`, `Secure` e `SameSite`, limite de tamanho e expiração; um cookie novo teria de repetir tudo isso.
4. **Configuração.** `i18n.query_param` e `i18n.session_key` aceitam de 1 a 32 caracteres entre letras, dígitos, `_`, `.` e `-`; outro valor faz o boot falhar com `RORS-I18N-001`. Vazio desliga o passo. `remember` com `i18n.session_key` vazio responde `RORS-I18N-005` (`500`): o app chama uma API que a configuração desligou.
5. **`Vary` automático.** Uma resposta que usa `Locale` varia com o `Accept-Language` e, com a preferência, com o `Cookie`; a query já faz parte da URL.
   - O extrator registra o `Accept-Language` na sessão da requisição (o método oculto `Session::vary_on`, sem alocação a mais nas requisições que não usam `Locale`), e a camada de sessão o acrescenta ao `Vary` da resposta sem repetir um nome que a action ou o Bridge já puseram, e sem mexer num `Vary: *`.
   - O `Vary: Cookie` já vem da camada de sessão sempre que a requisição traz uma sessão.
   - Uma action que não pede `Locale` não ganha `Vary`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Cookie `locale` próprio | Mais um cookie com atributos de segurança e tamanho a conferir, legível e alterável pelo cliente. A sessão já resolve isso, e quem quer um cookie próprio escreve o extrator |
| Preferência na tabela de usuários | O framework não conhece o modelo de usuário (o `rors generate auth` gera um no app). Na sessão, vale também para visitantes anônimos; o app pode copiar a coluna para a sessão no login |
| `?locale` com valor inválido respondendo `400` | Um link antigo ou digitado à mão quebraria a página por causa do idioma. Ignorar é o mesmo comportamento do `Accept-Language` |
| Middleware que resolve o idioma de toda requisição | Custo em toda rota, inclusive nas que não traduzem nada. O extrator só trabalha nas actions que pedem `Locale` |

## Consequências

- **Positivas:**
  - um seletor de idioma funciona com um link (`?locale=en`) ou com uma action que grava a preferência;
  - nada novo a proteger: a preferência usa a sessão existente, e a entrada é limitada e conferida contra os idiomas carregados;
  - um cache compartilhado (CDN, proxy) guarda uma versão por idioma, sem servir a página em inglês a quem pediu português.
- **Negativas e riscos:**
  - uma action que pede `Locale` agora responde em outro idioma para quem tem a preferência na sessão, mesmo com o `Accept-Language` igual;
  - `?locale=` e `locale` na sessão ficam reservados por padrão. Um app que já os usa para outra coisa troca o nome nas chaves ou desliga.
- **Migração e compatibilidade:**
  - sem mudança para quem não usa `?locale` nem grava `locale` na sessão: o `Accept-Language` continua valendo;
  - API nova: `Locale::remember`; chaves novas: `i18n.query_param` e `i18n.session_key`; código novo: `RORS-I18N-005`.
