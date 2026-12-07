# 0017. Frontend React no `rors new` e a skill `rors-page` (M4.6)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05](../05-frontend.md), [ADR 0015](0015-bridge-servidor.md), [ADR 0016](0016-contratos-typescript.md), [ADR 0010](0010-skills-essenciais.md), [docs/14](../14-ia-nativa.md)

## Contexto

O servidor do Bridge (ADR 0015) e os contratos TypeScript (ADR 0016) existem, mas um projeto novo ainda não tem frontend: quem quer uma página React precisa montar Vite, React, TypeScript e Tailwind à mão e acertar a ligação com o Bridge (manifest, `base`, nonce da CSP, servidor de desenvolvimento). O docs/05 promete o preset `fullstack` com `web/` pronto, e o docs/14 lista a skill `rors-page` entre as essenciais.

O cliente `@inertiajs/react` 3 é o que o npm entrega hoje e lê a página inicial de um elemento `<script data-page type="application/json">`. O shell do Bridge passou a gravar a página nesse formato antes deste incremento.

## Decisão

1. **O preset `fullstack` (o padrão do `rors new`) cria `web/`:**
   - `package.json` com `react`/`react-dom` 19, `@inertiajs/react` 3, `vite` 8, `@vitejs/plugin-react`, `tailwindcss` 4 com `@tailwindcss/vite` e `typescript`. Scripts `dev`, `build` (`tsc --noEmit && vite build`) e `typecheck`.
   - `vite.config.ts`: `build.outDir = "../public/build"` com `manifest: true` e entrada `src/main.tsx`, iguais aos padrões de `[frontend]`; `base = "/build/"` no build, para que CSS e imports dinâmicos apontem para `/build/assets/`; servidor fixo em `localhost:5173` com CORS para `localhost:3000`.
   - `tsconfig.json` estrito (`strict`, `noUncheckedIndexedAccess`, sem variáveis não usadas).
   - `src/main.tsx` com `createInertiaApp`: as páginas vêm de `import.meta.glob("./pages/**/*.tsx")`, e o `nonce` vem de `meta[property=csp-nonce]`, para que os estilos que o Inertia injeta passem pela CSP.
   - `src/pages/Home.tsx` e `src/styles/app.css` (`@import "tailwindcss"`).
   - `src/generated/contracts.ts` e `routes.ts` já gerados.
   - Os presets `api` e `minimal` continuam sem `web/`.
2. **A página inicial passa a ser uma página do Bridge:** a action `home.index` devolve `Page::new("Home", HomeProps { title, env })`, com `#[derive(Serialize, Contract)]`.
3. **Configuração gerada:**
   - `rors.toml` ganha `[frontend] kind = "react"`;
   - `config/development.toml` e `config/test.toml` ganham `frontend.dev_server = "http://localhost:5173"`. Os testes não precisam do build e não acessam a rede: só o HTML aponta para o Vite;
   - em produção os assets vêm do manifest, e o boot falha sem `npm run build` (ADR 0015).
4. **Arquivos gerados sem compilar:** a CLI grava `contracts.ts` e `routes.ts` com o próprio `rors-contract`, a partir da declaração de `HomeProps` e da rota `home.index`. Um teste da CLI compara a declaração com a saída do `#[derive(Contract)]` da mesma struct. Assim, o projeto novo passa em `rors contracts --check` antes da primeira compilação.
5. **`.gitignore` e `.gitattributes`:** `web/node_modules` e `public/build` ficam fora do Git. `web/src/generated/*.ts` usa `eol=lf`, porque o `--check` compara os bytes.
6. **`rors verify` ganha duas etapas quando existe `web/package.json`:**
   - `contracts`: roda `contracts --check --json` no binário da aplicação, **sem gravar**. O `verify` também é a ferramenta MCP do perfil `read`, que só verifica. Arquivos desatualizados (`RORS-CONTRACT-003`) viram **aviso**, que manda rodar `rors contracts`; outro erro de geração falha a etapa; uma saída que não se entende é aviso, nunca sucesso. Assim, uma action nova (`rors generate slice`) não quebra o `verify`. No CI, `rors contracts --check` falha se os arquivos versionados estiverem desatualizados.
   - `web`: roda `npm run typecheck` em `web/`. Sem `node_modules` ou sem npm, é **aviso**, para que o backend continue verificável numa máquina sem Node. Com a variável `CI` definida (e diferente de `false` e `0`), a mesma situação **falha**, para que o typecheck não seja pulado em silêncio no CI. Erro de tipo falha a etapa.
7. **Cadeia npm:** as dependências usam faixas `^`. O `AGENTS.md` gerado manda versionar `web/package-lock.json` e usar `npm ci` no CI e no build de produção, que instala exatamente as versões travadas.
8. **Skill `rors-page`** embutida, instalada por `rors new` e oferecida pelo `rors mcp`. Ela cobre:
   - a action com `Page` e as props com `Contract`;
   - `rors contracts`;
   - o componente em `web/src/pages/` com `routes.*` para links;
   - o que não colocar nas props;
   - o teste.

   O `AGENTS.md` do `fullstack` ganha a seção de frontend.
9. **Fora deste incremento:**
   - o pacote `@rors/react` (`createBridgeApp`, `useForm` com os erros do `422`, `Deferred`); por enquanto o projeto usa o `@inertiajs/react` diretamente;
   - `npm install` automático no `rors new`;
   - Vite iniciado pelo `rors server`;
   - SSR;
   - componentes de UI.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Publicar `@rors/react` antes do `web/` | Exige pacote npm publicado e versionado com o framework; o `@inertiajs/react` já funciona com o protocolo, e o wrapper pode entrar depois sem mudar o servidor |
| Rodar `npm install` no `rors new` | Rede e Node obrigatórios para criar um projeto, e tempo alto; fica explícito nos próximos passos |
| `verify` falhar quando os tipos gerados mudam | Toda action nova quebraria o `verify` até rodar outro comando; o aviso mantém o fluxo e o `--check` protege o CI |
| `verify` regravar os tipos gerados | O `verify` é a ferramenta MCP do perfil `read`, que não pode alterar a árvore de trabalho |
| `ignore-scripts=true` em `web/.npmrc` | Reduz a superfície de scripts de instalação, mas precisa ser confirmado com cada dependência nativa (Vite, Tailwind); fica para avaliação |
| Gerar `contracts.ts` compilando o projeto no `rors new` | Compilação de minutos no primeiro comando; a declaração conferida por teste dá o mesmo resultado |
| `web/` em todos os presets | Os presets `api` e `minimal` não servem HTML |

## Consequências

- **Positivas:**
  - `rors new` entrega uma página React tipada de ponta a ponta;
  - o `verify` confere os tipos do Rust no TypeScript;
  - agentes têm a skill e a seção do `AGENTS.md` para criar telas.
- **Negativas e riscos:**
  - as versões do npm ficam no template e precisam de manutenção;
  - o projeto passa a ter duas cadeias de ferramentas (Cargo e npm);
  - sem `npm run build`, o boot em produção falha. A falha é deliberada e diz o motivo.
- **Migração e compatibilidade:**
  - projetos existentes não mudam;
  - o `rors new` sem `--preset` passa a criar `web/`. Para o comportamento anterior, use `--preset api`;
  - o `verify` só ganha as etapas novas em projetos com `web/package.json`.
