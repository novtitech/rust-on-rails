import { useShared } from "@rors/react";
import type { ReactNode } from "react";

import type { SharedProps } from "../generated/contracts";

/**
 * Layout persistente de toda página (não remonta entre navegações). Mostra o flash que a
 * action anterior gravou com `flash.notice(..)` ou `flash.alert(..)`, lido de
 * `src/shared/layouts.rs` pelas props compartilhadas.
 */
export default function AppLayout({ children }: { children: ReactNode }) {
  const { flash } = useShared<Partial<SharedProps>>();
  return (
    <>
      {flash?.notice && (
        <p role="status" className="mx-auto mt-4 max-w-2xl rounded bg-green-50 p-3 text-green-800">
          {flash.notice}
        </p>
      )}
      {flash?.alert && (
        <p role="alert" className="mx-auto mt-4 max-w-2xl rounded bg-red-50 p-3 text-red-800">
          {flash.alert}
        </p>
      )}
      {children}
    </>
  );
}
