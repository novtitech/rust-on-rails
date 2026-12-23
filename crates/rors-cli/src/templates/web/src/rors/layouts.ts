/**
 * Layouts por pasta (ADR 0447): `src/pages/<pasta>/layout.tsx` envolve as páginas da pasta e
 * das subpastas, de fora para dentro, dentro do layout global (`AppLayout`).
 *
 * O layout é só visual. Quem decide o acesso é a action no servidor (`Current<User>`, policy e
 * `authorize!`), que nem envia a página sem autorização; uma checagem aqui não protege nada.
 */

/** As chaves do `import.meta.glob` que podem ter layout para `page` (`admin/users/Index`). */
export function layoutKeys(page: string): string[] {
  const dirs = page.split("/").slice(0, -1);
  return dirs.map((_, i) => `./pages/${dirs.slice(0, i + 1).join("/")}/layout.tsx`);
}

/** Os componentes de layout de `page` que existem em `layouts`, do mais externo ao mais interno. */
export function layoutChain(page: string, layouts: Record<string, unknown>): unknown[] {
  return layoutKeys(page).flatMap((key) => {
    const module = layouts[key];
    return typeof module === "object" && module !== null && "default" in module ? [module.default] : [];
  });
}
