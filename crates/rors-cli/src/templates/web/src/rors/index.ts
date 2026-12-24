/**
 * `@rors/react`: a camada do Rust on Rails sobre o `@inertiajs/react` (ADR 0021).
 *
 * O código fica no projeto (`web/src/rors/`) e o alias `@rors/react` aponta para cá
 * (`tsconfig.json` e `vite.config.ts`). Pode ser mudado à vontade.
 */
export { createBridgeApp, type BridgeAppOptions } from "./app";
export { useForm, type Form, type FormErrors, type SubmitOptions } from "./form";
export { csrfToken, type Route } from "./http";
export { layoutChain, layoutKeys } from "./layouts";
export { useShared } from "./shared";
export { uploadFile, type Upload, type UploadResult } from "./upload";
export { Deferred, Head, Link, router, usePage } from "@inertiajs/react";
