import type { Route } from "@rors/react";

/** Um link do menu do `AppLayout`. */
export interface NavLink {
  label: string;
  href: Route;
}

/**
 * Os links do menu do `AppLayout`, na ordem em que aparecem. O `rors generate scaffold`
 * acrescenta o da lista de cada recurso logo acima da marca `rors:nav`; sem a marca, ele não
 * mexe mais aqui. Edite à vontade.
 */
export const nav: NavLink[] = [
  // rors:nav
];
