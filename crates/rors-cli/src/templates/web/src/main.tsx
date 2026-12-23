import { createBridgeApp } from "@rors/react";
import AppLayout from "./layouts/AppLayout";
import "./styles/app.css";

// Cada action que devolve `Page::new("Nome", props)` renderiza `src/pages/Nome.tsx`, dentro
// do `AppLayout` e dos `layout.tsx` das pastas da página (`rors generate layout <pasta>`). Uma
// página com `layout` próprio fica com o dela.
createBridgeApp({
  pages: import.meta.glob(["./pages/**/*.tsx", "!./pages/**/layout.tsx"]),
  layouts: import.meta.glob("./pages/**/layout.tsx", { eager: true }),
  layout: (page) => <AppLayout>{page}</AppLayout>,
});
