import { createBridgeApp } from "@rors/react";
import "./styles/app.css";

// Cada action que devolve `Page::new("Nome", props)` renderiza `src/pages/Nome.tsx`.
createBridgeApp({
  pages: import.meta.glob("./pages/**/*.tsx"),
});
