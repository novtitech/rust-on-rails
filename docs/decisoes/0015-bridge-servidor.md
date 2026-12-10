# 0015. Bridge, lado do servidor: `Page`, protocolo compatível com o Inertia e assets do Vite (M4.4)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05 §5.2](../05-frontend.md#52-decisão-rors-bridge-como-padrão), [docs/08 §8.3](../08-sistema-web.md), [ADR 0012](0012-protecoes-http-padrao.md)

## Contexto

O documento 05 escolhe o **Bridge** como padrão do frontend: o roteamento e os dados ficam nas actions em Rust, e o React só renderiza. O protocolo é compatível com o do Inertia.js, para que o cliente maduro `@inertiajs/react` funcione sem mudanças.

O Bridge completo envolve várias peças: o protocolo no servidor, os tipos TypeScript gerados (`#[derive(Contract)]`, `routes.ts`), o projeto `web/` com Vite, React e Tailwind no `rors new`, a skill `rors-page` e o SSR. Entregar tudo de uma vez tornaria o incremento grande demais para revisar. O protocolo no servidor é a base das outras peças e pode ser testado sem Node.

## Decisão

1. **O Bridge entra em três incrementos:**
   - **M4.4 (este):** o lado do servidor;
   - **M4.5:** `#[derive(Contract)]` e a geração de `contracts.ts` e `routes.ts`;
   - **M4.6:** `web/` no `rors new` (Vite, React, TypeScript, Tailwind, `@inertiajs/react`) e a skill `rors-page`.

   O SSR, as props adiadas e preguiçosas e as props compartilhadas ficam para depois (as compartilhadas chegaram no ADR 0260, e as preguiçosas, pelo `PartialReload`, no ADR 0265).
2. **`rors::Page`**, a resposta de uma página:

   ```rust
   #[action(GET "/dashboard")]
   async fn dashboard(ctx: Ctx) -> Result<Page> {
       Ok(Page::new("Dashboard", DashboardProps { total: 3 }))
   }
   ```

   - As props precisam serializar para um objeto JSON. Fora disso, a resposta é `500` com `RORS-VIEW-004`.
   - A `Page` só guarda o componente e as props na resposta. Quem decide o formato é a camada `bridge`, porque o formato depende dos cabeçalhos da requisição.
3. **A camada `bridge`** fica na pilha padrão, mais perto da action que as outras camadas, e implementa o protocolo do Inertia (v2 e v3):
   - **Primeira visita**, sem `X-Inertia`: a resposta é o shell HTML (descrito no item 4).
   - **Navegação**, com `X-Inertia: true`: a resposta é o objeto da página em JSON (`component`, `props`, `url`, `version`), com `X-Inertia: true`.
   - As duas respostas acrescentam `X-Inertia` ao `Vary` (sem apagar o `Vary` da action), para que um cache não troque uma pela outra. Sem `Cache-Control` da action, levam `private, no-cache`, porque as props podem ter dados do usuário.
   - Toda página recebe a prop `errors` (um objeto vazio, se a action não a definiu), que é onde o `useForm` do cliente procura os erros.
   - **Versão dos assets:** um `GET` com `X-Inertia` e `X-Inertia-Version` diferente da versão atual recebe `409` com `X-Inertia-Location`. As barras iniciais do path são colapsadas (`//mal.test/x` vira `/mal.test/x`), para que o cabeçalho nunca aponte para outro host. O cliente então recarrega a página inteira e pega os assets novos. A versão é um hash do manifest do Vite, ou `dev` com o servidor de desenvolvimento.
   - **Recarga parcial:** com `X-Inertia-Partial-Component` igual ao componente da página, `X-Inertia-Partial-Data` mantém só as props listadas, e `X-Inertia-Partial-Except` remove as listadas. As props ainda são calculadas por inteiro; as props preguiçosas chegam depois.
   - **Redirecionamento:** depois de `PUT`, `PATCH` ou `DELETE` com `X-Inertia`, um `302` vira `303`, para que o navegador siga com `GET`.
   - **Erros:** continuam em problem+json, como no resto do framework. Mapear o `422` para os erros do formulário é trabalho do cliente (`@rors/react`, M4.6). O Inertia guarda os erros na sessão e redireciona; isso só será possível quando existirem sessões.
4. **Shell HTML.**
   - Contém a página como o Inertia 3 a lê: um elemento `script` com `data-page="app"` e `type="application/json"`, seguido de `<div id="app"></div>`, e os scripts do Vite. Dentro do `script`, `/` vira `\/` e `<` vira `\u003c`, como no SSR do Inertia: o texto das props não fecha o elemento nem abre um comentário, e o conteúdo continua sendo JSON válido. Esse elemento não é executado, então dispensa o nonce da CSP.
   - Todo `<script>` e todo `<link rel="stylesheet">` leva o nonce da CSP (ADR 0012). A `<meta property="csp-nonce">` entrega o nonce ao Vite (`html.cspNonce`) para os estilos que ele injeta.
   - **Com servidor de desenvolvimento (`frontend.dev_server`):** o shell inclui `@vite/client`, o preâmbulo do React Refresh e a entrada. A CSP ganha a origem do servidor de desenvolvimento, em HTTP e em WebSocket, na diretiva `default-src`, para imagens, fontes e o HMR. Os scripts já passam pelo nonce com `'strict-dynamic'`.
   - **Sem servidor de desenvolvimento:** o shell lê `<build_dir>/.vite/manifest.json`. A entrada vira `<script type="module">`, os CSS da entrada e dos imports viram `<link rel="stylesheet">`, e os imports viram `<link rel="modulepreload">`. Só `<build_dir>/assets/` é servida, em `/build/assets/`, com `Cache-Control: public, max-age=31536000, immutable`, porque os arquivos têm hash no nome. O manifest e arquivos ou pastas ocultos (`.algo`) não são servidos.
5. **Configuração em `[frontend]`:**

   ```toml
   [frontend]
   kind = "react"                    # none (padrão) | react
   entry = "src/main.tsx"            # chave da entrada no manifest do Vite
   build_dir = "public/build"        # saída do `vite build`; assets/ é servida em /build/assets/
   dev_server = ""                   # ex.: "http://localhost:5173" (só development e test)
   root_id = "app"
   lang = "pt-BR"
   ```

   - **Padrão:** `kind = "none"`, porque uma aplicação só de API não tem frontend. Uma `Page` com `kind = "none"` responde `500` com `RORS-VIEW-003`. Os valores `leptos` e `htmx` do docs/06 são planejados e, por enquanto, recusados no boot.
   - `[frontend]` deixa de ser seção reservada. Chaves desconhecidas nela passam a ser erro (`RORS-CFG-001`), inclusive `ssr` e `islands` do docs/06, que ainda não existem.
   - **Validação no boot (`RORS-VIEW-001`):**
     - `kind` diferente de `none` e `react`;
     - `dev_server` fora de `development` e `test`, porque a página carregaria scripts de outra máquina;
     - `dev_server` que não é `http(s)://host[:porta]`;
     - `entry` vazio ou com `..`;
     - `build_dir` vazio, absoluto, com `.` ou `..`, ou que resolva (seguindo links simbólicos) para fora da raiz do projeto ou para a própria raiz: o conteúdo de `assets/` dela é público;
     - `root_id` fora de `[A-Za-z0-9_-]`;
     - `lang` fora de `[A-Za-z0-9-]`.
   - **Manifest (`RORS-VIEW-002`):** fora de `development` e `test`, com `kind = "react"`, o manifest precisa existir e conter a entrada, senão o boot falha. Em desenvolvimento, sem servidor de desenvolvimento, o manifest é relido a cada página: a falta dele vira `500` com a dica de rodar o Vite.
6. **Onde fica o código.** A camada e a `Page` ficam em `rors-web` (módulo `bridge`), e não no `rors-view` previsto no docs/03. A camada precisa do nonce da CSP, da configuração e da pilha padrão, que são do `rors-web`. O `rors-view` passa a existir quando chegarem os templates Askama e o SSR.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Protocolo próprio | O `@inertiajs/react` já resolve histórico, formulários, progresso e recargas parciais; ser compatível poupa um cliente inteiro |
| A action decide entre JSON e HTML (extrator `BridgeRequest`) | Toda action de página repetiria a lógica; o protocolo ficaria espalhado e fácil de errar |
| Ler o manifest só no boot, também em desenvolvimento | Cada `vite build` exigiria reiniciar o servidor |
| Converter `422` em redirecionamento com erros, como o Inertia | Exige sessão para guardar os erros entre as requisições; as sessões chegam com a autenticação |
| `tower-http` `ServeDir` para `/build/assets/` (escolhida) contra código próprio | O `ServeDir` já trata `..`, `Range`, `ETag` e tipos MIME; escrever isso seria repetir trabalho auditado |

## Consequências

- **Positivas:**
  - uma action devolve `Page::new(componente, props)` e funciona tanto na primeira visita quanto na navegação do Inertia;
  - assets novos recarregam a página no cliente, sem estado velho;
  - a CSP estrita continua valendo, inclusive com o servidor de desenvolvimento do Vite.
- **Negativas e riscos:**
  - as props vão inteiras no HTML da primeira visita e são públicas para quem vê a página. Dados sensíveis não podem ir nas props;
  - sem os tipos gerados (M4.5), o TypeScript ainda não confere as props;
  - a recarga parcial ainda calcula todas as props no servidor;
  - os arquivos de `/build/assets/` contam no limite de requisições (ADR 0013), e uma página com muitos chunks gasta várias fichas por visita. Em produção, o recomendado é servir `/build/assets/` por um CDN ou proxy, ou criar uma regra própria para o path;
  - links simbólicos dentro de `build_dir/assets` são seguidos pelo `ServeDir`. A pasta é gerada pelo Vite e não deve conter links.
- **Migração e compatibilidade:**
  - `[frontend]` era seção reservada e aceitava qualquer chave; agora as chaves desconhecidas são erro. Com o padrão `kind = "none"`, nada muda para quem não usa `Page`.
  - A camada `bridge` só altera respostas que contêm uma `Page`, ou redirecionamentos `302` de requisições com `X-Inertia`.
