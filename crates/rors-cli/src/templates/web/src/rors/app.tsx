import { createInertiaApp, type ResolvedComponent } from "@inertiajs/react";
import type { ComponentType, ReactNode } from "react";
import { createRoot } from "react-dom/client";

import { layoutChain } from "./layouts";

type PageModule = { default: ResolvedComponent };
type LayoutComponent = ComponentType<{ children: ReactNode }>;

export interface BridgeAppOptions {
  /** As páginas, normalmente `import.meta.glob("./pages/**\/*.tsx")`. */
  pages: Record<string, () => Promise<unknown>>;
  /** Layout persistente: envolve toda página e não remonta entre navegações. */
  layout?: (page: ReactNode) => ReactNode;
  /**
   * Layouts por pasta, normalmente `import.meta.glob("./pages/**\/layout.tsx", { eager: true })`:
   * cada um envolve as páginas da sua pasta, dentro de `layout` (ADR 0447).
   */
  layouts?: Record<string, unknown>;
  /** Barra de progresso nas navegações lentas (padrão: depois de 250 ms). */
  progress?: { delay?: number; color?: string } | false;
}

/**
 * Inicia o app React do Bridge: a action que devolve `Page::new("Nome", props)` renderiza
 * `src/pages/Nome.tsx`. Usa o nonce da CSP da página nos estilos que o Inertia injeta.
 */
export function createBridgeApp({ pages, layout, layouts = {}, progress }: BridgeAppOptions) {
  return createInertiaApp({
    resolve: async (name) => {
      const page = pages[`./pages/${name}.tsx`];
      if (!page) throw new Error(`Página "${name}" não encontrada em web/src/pages/`);
      const component = ((await page()) as PageModule).default;
      // Uma página com `layout` próprio fica com o dela.
      if (!("layout" in component)) {
        const nested = layoutChain(name, layouts) as LayoutComponent[];
        if (layout || nested.length > 0) {
          const wrap = (page: ReactNode) => {
            const inner = nested.reduceRight<ReactNode>((child, Layout) => <Layout>{child}</Layout>, page);
            return layout ? layout(inner) : inner;
          };
          Object.assign(component, { layout: wrap });
        }
      }
      return component;
    },
    setup({ el, App, props }) {
      createRoot(el).render(<App {...props} />);
    },
    progress: progress === false ? false : { delay: 250, ...progress },
    nonce: document.querySelector<HTMLMetaElement>('meta[property="csp-nonce"]')?.nonce,
  });
}
