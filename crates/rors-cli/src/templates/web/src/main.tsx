import { createBridgeApp } from "@rors/react";
import AppLayout from "./layouts/AppLayout";
import "./styles/app.css";

// Cada action que devolve `Page::new("Nome", props)` renderiza `src/pages/Nome.tsx`, dentro
// do `AppLayout` (uma página com `layout` próprio fica com o dela).
createBridgeApp({
  pages: import.meta.glob("./pages/**/*.tsx"),
  layout: (page) => <AppLayout>{page}</AppLayout>,
});
