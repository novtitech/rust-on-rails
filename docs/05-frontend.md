# 5. Frontend: React + TypeScript + Vite + Tailwind (e a alternativa em Rust)

## 5.1 Avaliação das estratégias de renderização

| Estratégia | O que é | Prós | Contras | Veredito no RoRs |
|------------|---------|------|---------|------------------|
| **SPA + API** | React consome uma API JSON | Simples de entender, desacoplado | Duas camadas de roteamento, estado de servidor duplicado no cliente, SEO fraco, contrato informal | Suportado (`--api`), mas não é o padrão |
| **SSR** | HTML renderizado no servidor e depois hidratado | SEO, primeiro paint rápido | Precisa de um runtime JS no servidor | **Opcional por página** |
| **Streaming SSR** | O HTML é enviado em partes (`renderToReadableStream` + Suspense) | TTFB baixo com dados lentos | Complexidade na fronteira de erros | Incluído no modo SSR |
| **React Server Components** | Componentes que executam só no servidor | Menos JS no cliente | Protocolo acoplado ao bundler e ao runtime Node, e ecossistema ainda em consolidação fora do Next.js | **Adiado para v2**: o Bridge cobre ~80% do benefício (dados vêm do servidor) sem o acoplamento |
| **Hidratação parcial** | Só partes interativas são hidratadas | Menos JS executado | Exige SSR | Implementado via Islands |
| **Islands Architecture** | HTML estático do servidor com "ilhas" React interativas | Excelente para sites de conteúdo e e-commerce público | Pouco natural para apps muito interativos (dashboards) | **Modo `islands`** para páginas públicas |

## 5.2 Decisão: **RoRs Bridge** como padrão

O Bridge é um protocolo de **SPA dirigida pelo servidor**: o roteamento e os dados ficam no Rust, e a renderização fica no React. Não existe API intermediária para escrever nem estado de servidor para sincronizar no cliente.

> **Decisão pragmática:** o Bridge é **compatível com o protocolo do Inertia.js**. Isso permite usar o adaptador `@inertiajs/react` já maduro, enquanto o RoRs adiciona a camada de tipos por cima (`@rors/react`).

> **Estado (M4.4, [ADR 0015](decisoes/0015-bridge-servidor.md)):** o lado do servidor está pronto.
> - **Página:** a action devolve `rors::Page::new("Componente", props)`, e a camada `bridge` responde com o shell HTML na primeira visita ou com o JSON da página nas navegações (`X-Inertia`).
> - **Protocolo:** versão dos assets (`409` com `X-Inertia-Location`), recargas parciais (`X-Inertia-Partial-Data`/`-Except`) e `302` → `303` depois de `PUT`, `PATCH` e `DELETE`.
> - **Assets:** vêm do servidor de desenvolvimento do Vite (`frontend.dev_server`, só em `development` e `test`) ou do manifest do `vite build`; só `<build_dir>/assets/` é pública, em `/build/assets/`. Todo script leva o nonce da CSP.
> - **Configuração:** `[frontend]` com `kind = "react"`.
> - **Contratos (M4.5, [ADR 0016](decisoes/0016-contratos-typescript.md)):** `#[derive(Contract)]` declara o tipo em `contracts.ts`, seguindo o JSON do serde (`rename_all`, `rename`, `skip`, `skip_serializing_if`), e `routes.ts` traz uma função por action (`routes.products.show({ id })` → `{ url, method }`). `rors contracts [--check]` grava ou confere os dois arquivos em `frontend.generated_dir`. Enums com dados viram uniões, também com `tag`, `content` ou `untagged`, e o JSON Schema deles é um `oneOf` ([ADR 0270](decisoes/0270-enums-com-dados-nos-contratos.md)); o `///` de cada variante e de cada campo de variante vira JSDoc e `description` ([ADR 0294](decisoes/0294-jsdoc-das-variantes-nos-contratos.md)). Um campo que vai sair da API se marca com `#[contract(deprecated = "Use `price_cents`.")]` (ou só `#[contract(deprecated)]`): ganha `@deprecated` no JSDoc e `deprecated: true` no JSON Schema, e o `rors contracts` não conta isso como quebra ([ADR 0336](decisoes/0336-campos-depreciados-nos-contratos.md)). Uma struct com `#[serde(flatten)]` vira a interseção dos próprios campos com os tipos achatados, e o schema, um `allOf` ([ADR 0271](decisoes/0271-flatten-nos-contratos.md)); num `Option<T>`, a interseção é com "todos os campos de `T` ou nenhum" ([ADR 0296](decisoes/0296-flatten-num-option-nos-contratos.md)). Um tipo genérico (`Listing<T>`) é declarado uma vez com os parâmetros e usado com os argumentos (`Listing<Stock>`), com o JSON Schema inline em cada uso ([ADR 0272](decisoes/0272-genericos-nos-contratos.md)); um lifetime (`&'a str`, `Cow<'a, str>`) some no TypeScript e no JSON Schema ([ADR 0297](decisoes/0297-lifetimes-nos-contratos.md)). Limites na definição do genérico, parâmetros `const` e o `flatten` num mapa ainda não são aceitos (`RORS-CONTRACT-005`), e o `channels.ts` é planejado. Com actions em `/api`, grava também o `openapi.json` e o `api-client.ts` ([ADR 0196](decisoes/0196-api-client-ts.md)).
> - **`i18n.ts` (M5.10, [ADR 0047](decisoes/0047-i18n-ts.md)):** com `.i18n(..)`, o `rors contracts` também grava `i18n.ts`: as mensagens dos `.ftl` do servidor compiladas para TypeScript, com `t("chave", { arg })` tipado, `setLocale` e `negotiate`. O idioma inicial vem de `navigator.languages`. Carregar só o idioma ou as mensagens da página é planejado.
> - **Projeto (M4.6, [ADR 0017](decisoes/0017-frontend-no-rors-new.md)):** o preset `fullstack` do `rors new` cria `web/` com React 19, Vite 8, Tailwind 4, TypeScript estrito e `@inertiajs/react` 3. A página inicial é uma `Page` com props `Contract`. O `rors verify` confere os tipos gerados (etapa `contracts`, aviso se desatualizados) e roda o `typecheck` (etapa `web`; sem dependências instaladas é aviso, e falha no CI). A skill `rors-page` ensina a criar telas, e o `rors g page <fatia>/<Pagina>` gera a action, as props, o componente e o teste de uma tela nova ([ADR 0216](decisoes/0216-generate-page.md)).
> - **`@rors/react` (M4.10, [ADR 0021](decisoes/0021-rors-react-no-projeto.md)):** é código no projeto (`web/src/rors/`), acessado pelo alias `@rors/react`. Traz `createBridgeApp` (com o nonce da CSP e um layout persistente opcional), `useForm(route, inicial)`, que envia JSON com o token contra CSRF e põe os erros do `422` em `form.errors.<campo>`, e `Link`, `router`, `usePage`, `Head` e `Deferred` reexportados. `useShared` e `<Deferred>` (ver abaixo); atualização otimista, upload, `can(...)` e `useChannel` dos exemplos abaixo são planejados; o `t(...)` vem de `@/generated/i18n` (M5.10).
> - **Props compartilhadas ([ADR 0260](decisoes/0260-props-compartilhadas.md)):** `App::builder().shared_props::<T>()` registra um extrator do Axum (`FromRequestParts<Ctx>`) que serializa para um objeto JSON. A camada `bridge` o roda depois da action, só quando a resposta é uma `Page`, e põe o resultado em `props.shared`, também nas recargas parciais. A rejeição do extrator vira a resposta (um `401`, por exemplo), e uma página com a prop `shared` dá `500` com `RORS-VIEW-005`. No cliente, `useShared<T>()` lê `props.shared`; sem `shared_props`, devolve `{}`. O preset `fullstack` do `rors new` já as registra ([ADR 0262](decisoes/0262-layout-com-flash-no-projeto.md)): `src/shared/layouts.rs` declara `SharedProps` com o flash (`FlashMessages`, [ADR 0261](decisoes/0261-flash.md)), e `web/src/layouts/AppLayout.tsx`, o layout persistente de toda página, mostra `notice` e `alert`. O `rors g auth` acrescenta o usuário logado (`user`, só com o `id` e o `email`, [ADR 0264](decisoes/0264-usuario-nas-props-compartilhadas.md)); as permissões ficam por conta da aplicação, como campos novos do `SharedProps`.
> - **Recarga parcial calculada pela action ([ADR 0265](decisoes/0265-partial-reload.md)):** o extrator `PartialReload` diz à action o que a recarga parcial pediu. `reload.wants("Pagina", "prop")` é falso só numa recarga parcial dessa página que deixou a prop de fora (por `only` ou `except`): a action pula a consulta que a camada descartaria. `reload.requested("Pagina", "prop")` faz a prop preguiçosa: ela só é calculada numa recarga parcial dessa página que a pede pelo nome em `only`, e fica fora da primeira visita e das navegações.
> - **Props adiadas ([ADR 0266](decisoes/0266-props-adiadas.md)):** `Page::new(..).defer("prop")` (ou `.defer_in("grupo", "prop")`) anuncia a prop em `deferredProps` do objeto da página, e ela fica fora da primeira resposta. Logo depois de mostrar a página, o cliente a busca numa recarga parcial, uma por grupo, e a action a calcula com `reload.requested(..)`. No React, `<Deferred data="prop" fallback={…}>` mostra o `fallback` até ela chegar. A recarga parcial não anuncia as adiadas de novo. O `rors g page <fatia>/<Pagina> --defer <prop>` gera as três peças juntas, com o teste das duas visitas ([ADR 0284](decisoes/0284-prop-adiada-no-generate-page.md)).
> - **Planejados:** o pacote `@rors/react` publicado no npm; SSR; os atributos `#[bridge(lazy)]` e `#[bridge(defer)]` do exemplo abaixo, no lugar do `requested(..)` e do `.defer(..)`. Por enquanto a `Page` não tem o parâmetro de tipo `Page<T>` dos exemplos abaixo, e os erros de validação continuam em problem+json (`422`).

### Como funciona

```mermaid
sequenceDiagram
    participant B as Navegador
    participant S as Servidor RoRs
    B->>S: GET /products (primeira visita)
    S-->>B: HTML shell + JSON {component, props} (+ HTML do SSR, se habilitado)
    Note over B: React monta catalog/ProductsIndex com as props
    B->>S: clique em link → GET /products/42 (header X-Bridge: true)
    S-->>B: JSON {component: "catalog/ProductShow", props: {...}}
    Note over B: troca de página sem reload, com histórico
    B->>S: POST /products (formulário)
    S-->>B: 422 {errors: {name: [...]}} ou 303 redirect → nova página
```

### Lado Rust

```rust
#[derive(Serialize, Contract)]
pub struct ProductsIndex {
    pub products: Paginated<ProductCard>,
    pub filter: ProductFilter,
    #[bridge(defer)]                       // carregada depois do primeiro paint
    pub recommendations: Deferred<Vec<ProductCard>>,
}

Ok(Page::new("catalog/ProductsIndex", props).ssr())   // .ssr() é opcional por página
```

### Lado TypeScript (tipos gerados)

```tsx
// web/src/pages/catalog/ProductsIndex.tsx
import type { ProductsIndex } from "@/generated/contracts";
import { routes } from "@/generated/routes";
import { Link, useForm, Deferred } from "@rors/react";
import { t } from "@/generated/i18n";

export default function ProductsIndexPage({ products, filter, recommendations }: ProductsIndex) {
  return (
    <section className="grid grid-cols-2 gap-6 md:grid-cols-4">
      {products.items.map((p) => (
        <Link key={p.id} href={routes.products.show({ id: p.id })} className="rounded-xl border p-4 hover:shadow">
          <h3 className="font-semibold">{p.name}</h3>
          <p className="text-sm text-gray-600">{t("catalog-stock", { count: p.stock })}</p>
        </Link>
      ))}
      <Deferred data={recommendations} fallback={<Skeleton />}>
        {(items) => <Recommendations items={items} />}
      </Deferred>
    </section>
  );
}
```

```tsx
// formulário com erros de validação tipados
const form = useForm<ProductForm>(routes.products.create(), { name: "", price: "0.00", stock: 0 });
// form.errors.name?: string[]  ← tipo derivado do struct Rust
```

### O que é gerado em `web/src/generated/` (não editar)

| Arquivo | Origem |
|---------|--------|
| `contracts.ts` | Todo struct ou enum com `#[derive(Contract)]` |
| `routes.ts` | Toda `#[action]` com nome, com parâmetros tipados |
| `channels.ts` | Todo `#[channel]` e seu tipo de mensagem |
| `i18n.ts` | Chaves dos `.ftl` com os argumentos tipados |
| `api-client.ts` | Cliente tipado para as actions de `--api` (com OpenAPI em `openapi.json`) |

O mesmo `#[derive(Contract)]` também gera o JSON Schema 2020-12 de cada tipo (`Contract::schema()`), base do OpenAPI 3.1 das APIs ([ADR 0074](decisoes/0074-json-schema-dos-contratos.md)); `rors_contract::schema::components` reúne todos em `components.schemas`. Com actions em `/api`, o `rors contracts` grava também o `openapi.json`, com as operações lidas da assinatura de cada action ([ADR 0075](decisoes/0075-documento-openapi.md)), e o `api-client.ts`, com uma função tipada por action ([ADR 0196](decisoes/0196-api-client-ts.md)): `await api.v1.products.show({ id })` devolve o `ProductResource`, manda o `Authorization: Bearer` de `{ token }`, o `Idempotency-Key` de `{ idempotencyKey }` e o token contra CSRF do cookie `XSRF-TOKEN`, e lança `ApiError` (com `status`, `problem` e `code`) fora de `2xx`. Um corpo ou uma resposta sem `Contract` é `unknown`.

A geração roda incrementalmente no `rors server` e de forma obrigatória no `rors build`. Se o TS não compilar contra os tipos novos, o build falha.

## 5.3 SSR: como renderizar React em um servidor Rust

| Opção | Como | Quando usar |
|-------|------|-------------|
| **Pool de isolates V8 embutido** (padrão do modo SSR) | `deno_core` executa o bundle SSR do Vite dentro do processo Rust, com um pool de isolates por núcleo | Deploy de binário único. Custa ~+30 MB no binário e memória por isolate |
| **Sidecar** (Bun ou Node) | Processo separado acessado via socket Unix | Muito tráfego SSR ou libs que dependem de APIs do Node |

As duas opções suportam **streaming** (`renderToReadableStream`). O servidor Rust repassa os chunks diretamente na resposta HTTP. Se o SSR falhar ou estourar o timeout, a página cai para renderização no cliente (degradação graciosa, registrada na telemetria).

## 5.4 Modo Islands (páginas de conteúdo)

Para páginas públicas como home, vitrine e blog, o HTML vem de templates **Askama** (Rust, verificados em compilação) e só os componentes interativos são React:

```html
{# app/src/features/catalog/templates/product.html #}
<h1>{{ product.name }}</h1>
<p>{{ product.price|money }}</p>
{{ island("AddToCart", AddToCartProps { product_id: product.id, stock: product.stock }) }}
{{ island("Reviews", ReviewsProps { product_id: product.id }, hydrate = "visible") }}
```

As estratégias de hidratação são `load`, `idle`, `visible` e `media`. Uma página Islands típica envia apenas o JS das ilhas presentes.

## 5.5 A alternativa em Rust: Leptos (`--frontend=leptos`)

| Critério | React + Bridge | **Leptos** |
|----------|---------------|------------|
| Linguagem única | ❌ (Rust + TS) | ✅ (só Rust) |
| Compartilhamento de tipos | Gerado (specta) | **Nativo**: são os mesmos tipos |
| Reatividade | Virtual DOM | **Sinais de granularidade fina**, sem VDOM |
| SSR + streaming + islands | Via runtime JS | **Nativo em Rust**, sem V8 |
| Server functions | Actions + Bridge | `#[server]` isomórficas |
| Tamanho do WASM e JS | JS do React | WASM (inicial maior, que depois compensa em apps grandes) |
| Ecossistema de componentes | **Enorme** (shadcn/ui, Radix, TanStack…) | Pequeno, em crescimento |
| Contratação | **Fácil** | Difícil |
| Tailwind | ✅ | ✅ |

**Recomendação:**
- **React + Bridge (padrão)** para a maioria dos times empresariais, por causa do ecossistema, da contratação e da maturidade.
- **Leptos** quando o time é 100% Rust, quando se quer eliminar o runtime JS no servidor ou quando performance de renderização e consistência de tipos são críticas. Nesse caso, Leptos é **tecnicamente superior**, e o RoRs o trata como opção de primeira classe: `rors new app --frontend=leptos` gera páginas `.rs` no lugar de `.tsx`, e Records, Actions, Policies e Jobs continuam idênticos.

Outras opções avaliadas: **Dioxus** (forte em multiplataforma desktop/mobile, adapter na fase 3) e **HTMX + Askama** (`--frontend=htmx`, ótimo para backoffice com zero build de JS).

## 5.6 Tailwind e design system

- Tailwind v4 configurado por padrão via plugin do Vite.
- `rors generate scaffold` gera as páginas com classes Tailwind direto nos elementos ([ADR 0042](decisoes/0042-generate-scaffold.md)) e põe o link da lista no menu do `AppLayout`, a lista `nav` de `web/src/layouts/nav.ts` ([ADR 0316](decisoes/0316-menu-de-navegacao-do-scaffold.md)); o `rors generate page --nav` faz o mesmo com uma página avulsa ([ADR 0317](decisoes/0317-pagina-no-menu.md)). Planejado: componentes no estilo **shadcn/ui** copiados para `web/src/components/ui/`, com o código no projeto e sem dependência opaca.
- Os e-mails têm templates Askama de texto e HTML (M5.11, [ADR 0048](decisoes/0048-templates-de-email.md)). Planejado: um preset Tailwind com o CSS inline no build.

## 5.7 Integração React em detalhe

### Boot do cliente

```tsx
// web/src/main.tsx (gerado por `rors new`)
import { createBridgeApp } from "@rors/react";
import AppLayout from "@/layouts/AppLayout";
import "./styles/app.css";

createBridgeApp({
  // cada página é um chunk separado (code splitting automático por página); os layouts não são páginas
  pages: import.meta.glob(["./pages/**/*.tsx", "!./pages/**/layout.tsx"]),
  // layouts por pasta: pages/admin/layout.tsx envolve as páginas de pages/admin/ (ADR 0447)
  layouts: import.meta.glob("./pages/**/layout.tsx", { eager: true }),
  layout: (page) => <AppLayout>{page}</AppLayout>,  // layout global persistente: não remonta entre navegações
  progress: { delay: 150 },                         // barra de progresso em navegações lentas
});
```

### Layouts

> **Estado ([ADR 0447](decisoes/0447-layouts-por-pasta.md)):** existem o layout global e os layouts por pasta.

- **Global:** `web/src/layouts/AppLayout.tsx` envolve toda página, com o menu de `nav.ts` e as props compartilhadas (`useShared<SharedProps>()`, [ADR 0260](decisoes/0260-props-compartilhadas.md)).
- **Por pasta:** `web/src/pages/<pasta>/layout.tsx` envolve as páginas da pasta e das subpastas, de fora para dentro, dentro do `AppLayout`. A página `admin/reports/Index` fica em `AppLayout > admin/layout > admin/reports/layout`. A moldura não remonta entre as navegações dentro da pasta. `rors generate layout admin` cria o arquivo.
- **Da página:** `Pagina.layout = ...` substitui a cadeia inteira daquela página.
- Os layouts por pasta vão no pacote inicial (`eager`), sem pedaço próprio: mantenha-os leves e carregue o que for pesado sob demanda dentro deles.
- **O layout é só visual.** Ele roda no navegador do usuário e não roda de novo a cada navegação; uma checagem de login ou de papel nele não protege nada. O acesso é decidido pela action no servidor (`Current<User>`, policy e `authorize!`), que nem envia a página sem autorização.

### Recursos do `@rors/react`

| Recurso | API | Detalhe |
|---------|-----|---------|
| Props compartilhadas | `useShared<SharedProps>()` | Um extrator do servidor registrado com `App::builder().shared_props::<SharedProps>()`, em `props.shared` de toda página (usuário atual, locale, flash com `FlashMessages`); as permissões de fábrica são planejadas |
| Navegação | `<Link href={routes.x()}>`, `router.visit()` | Prefetch em hover/viewport (`prefetch="hover"`) |
| Formulários | `useForm<T>(route, initial)` | Erros tipados, `processing`, `isDirty`, upload com progresso |
| Recarga parcial | `router.reload({ only: ["products"] })` | O servidor calcula só as props pedidas: `PartialReload::wants` e, para as props preguiçosas, `PartialReload::requested` ([ADR 0265](decisoes/0265-partial-reload.md)); o `#[bridge(lazy)]` é planejado |
| Props adiadas | `<Deferred>` | Dados lentos buscados logo depois do primeiro paint: `Page::defer` no servidor ([ADR 0266](decisoes/0266-props-adiadas.md)); o `#[bridge(defer)]` é planejado |
| Atualização otimista | `useForm(..., { optimistic: (props) => … })` | Com rollback automático se o servidor rejeitar |
| Permissões no cliente | `can("products.update", product)` | Espelho **apenas visual** das policies (o servidor sempre revalida) |
| Tempo real | `useChannel`, `useEventSource`, `#[bridge(live)]` | Ver [Sistema Web](08-sistema-web.md) |
| I18n | `t("catalog-stock", { count })` | Mesmos arquivos `.ftl` do servidor, compilados em `i18n.ts` (M5.10); carregar por locale e por página é planejado |
| Estado de servidor no cliente | TanStack Query (opcional) | Só para islands ou para telas altamente interativas que consomem a API |

## 5.8 CSR (Client-Side Rendering)

O RoRs suporta três modos de renderização, escolhidos **por página**. Nenhum é global.

| Modo | Como declarar | Primeiro HTML | Melhor para |
|------|---------------|---------------|-------------|
| **CSR** (padrão do Bridge) | `Page::new(...)` | Shell + JSON das props. O React renderiza no cliente | Áreas logadas, dashboards, backoffice |
| **SSR + hidratação** | `Page::new(...).ssr()` | HTML completo + props. O React hidrata | Páginas públicas com SEO, primeiro paint crítico |
| **SSR em streaming** | `Page::new(...).ssr().stream()` | HTML em partes (Suspense) | Páginas com dados lentos (recomendações, reviews) |
| **Islands** | Template Askama + `island(...)` | HTML do Rust. Só as ilhas hidratam | Conteúdo, vitrine, landing pages |
| **SPA desacoplada** | `rors new --api` + `web/` independente | Estático (CDN) | Times de frontend separados, apps móveis híbridos |

Mesmo no CSR, o Bridge evita o "waterfall" típico de SPA: as props chegam **no mesmo response** do HTML inicial, então não existe a sequência "carrega o JS → busca dados → renderiza".

## 5.9 Server Components: posição e plano

| Aspecto | Situação |
|---------|----------|
| O que o RSC resolve | Mover busca de dados e lógica pesada para o servidor, enviando menos JS |
| O que o Bridge já resolve | A busca de dados **já** é no servidor (Rust). O cliente recebe props prontas |
| O que falta ao Bridge | Componentes que **renderizam** no servidor sem enviar seu JS (ex.: markdown pesado, syntax highlighting) |
| Obstáculo | O RSC exige um runtime JS no servidor integrado ao bundler (protocolo Flight), o que acopla o deploy a Node, Bun ou V8 |

**Plano em três passos:**
1. **v1 (agora):** islands + `Page` cobrem o caso "menos JS".
2. **v2:** modo experimental `--rsc` usando o plugin RSC do Vite. O servidor Rust busca os dados e entrega as props ao runtime JS embutido (o mesmo pool de isolates do SSR), que serializa o payload Flight. Os Server Components **não acessam o banco diretamente**, porque os dados vêm sempre de actions Rust e as regras de policy ficam em um lugar só.
3. **v3:** avaliar "Server Components em Rust" (renderização de componentes Leptos no servidor enviados como HTML parcial dentro de uma árvore React). É experimental.

## 5.10 Bundling e entrega de assets

| Etapa | Ferramenta | Detalhe |
|-------|------------|---------|
| Bundler | **Vite** (com Rolldown, bundler escrito em Rust) | Dev com ESM nativo e HMR. Build de produção com tree-shaking e minificação |
| CSS | Tailwind v4 (motor Oxide) | Só as classes usadas, com CSS crítico por página quando há SSR |
| Code splitting | Um chunk por página + chunks de vendor compartilhados | `import.meta.glob` com carregamento sob demanda |
| Pré-carregamento | Manifest do Vite lido pelo Rust | `<link rel="modulepreload">` só dos chunks da página. **103 Early Hints** enviados antes do processamento da action |
| Fingerprint | Hash de conteúdo no nome | `Cache-Control: public, max-age=31536000, immutable` |
| Compressão | Brotli e zstd **pré-comprimidos no build** | Sem custo de CPU por requisição |
| Integridade | Hashes SRI (`integrity=`) gerados | Proteção contra CDN comprometida |
| Embutir no binário | `rust-embed` em release | Deploy de um arquivo só. Opcional: `--assets cdn` envia para S3/R2/Blob/GCS e reescreve URLs |
| Source maps | Gerados, mas **não** servidos publicamente | Enviados ao Sentry ou outro rastreador de erros no `rors deploy` |
| Orçamento de tamanho | `[frontend.budget] page_js = "150KB"` em `rors.toml` | O `rors build` falha se uma página exceder o orçamento (`RORS-VIEW-006`). Existe ([ADR 0354](decisoes/0354-orcamento-de-javascript-por-pagina.md)): cada página é uma entrada dinâmica do manifest, e o peso é a soma dos `.js` da entrada, da página e dos `imports` estáticos das duas, sem compressão; vazio desliga. O CSS tem o próprio orçamento, `page_css`, com o `css` dos mesmos chunks ([ADR 0355](decisoes/0355-orcamento-de-css-por-pagina.md)). Com `measure = "gzip"`, os dois medem o tamanho em gzip, no nível 6 ([ADR 0358](decisoes/0358-orcamento-medido-em-gzip.md)) |
| Versionamento | Hash do manifest no protocolo Bridge | Se o cliente estiver desatualizado após um deploy, ele recarrega automaticamente na próxima navegação |
