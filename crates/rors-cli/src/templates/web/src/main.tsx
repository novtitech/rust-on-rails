import { createInertiaApp, type ResolvedComponent } from "@inertiajs/react";
import { createRoot } from "react-dom/client";
import "./styles/app.css";

// Cada action que devolve `Page::new("Nome", props)` renderiza `src/pages/Nome.tsx`.
const pages = import.meta.glob<{ default: ResolvedComponent }>("./pages/**/*.tsx");

createInertiaApp({
  resolve: async (name) => {
    const page = pages[`./pages/${name}.tsx`];
    if (!page) throw new Error(`Página "${name}" não encontrada em web/src/pages/`);
    return (await page()).default;
  },
  setup({ el, App, props }) {
    createRoot(el).render(<App {...props} />);
  },
  // A CSP do servidor exige o nonce da requisição nos estilos que o Inertia injeta.
  nonce: document.querySelector<HTMLMetaElement>('meta[property="csp-nonce"]')?.nonce,
});
