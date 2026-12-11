import { usePage } from "@inertiajs/react";

/**
 * Props compartilhadas: o que `App::builder().shared_props::<T>()` extrai da requisição e o
 * servidor põe em `props.shared` de toda página (ADR 0260). Usuário atual, flash e locale
 * ficam aqui, lidos pelo layout sem que cada action os repita.
 *
 * O tipo `T` espelha o `struct` do servidor. Sem `shared_props`, devolve um objeto vazio.
 */
export function useShared<T extends object = Record<string, unknown>>(): T {
  const shared = usePage().props.shared;
  return (typeof shared === "object" && shared !== null ? shared : {}) as T;
}
