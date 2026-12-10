import { router } from "@inertiajs/react";
import { useCallback, useRef, useState } from "react";

import { type Problem, type Route, csrfToken, readJson } from "./http";

/** Erros por campo (`422` do servidor), com `_form` para erros que não são de um campo. */
export type FormErrors<T> = Partial<Record<Extract<keyof T, string> | "_form", string[]>>;

export interface SubmitOptions {
  /** Página a visitar depois do sucesso (ex.: `routes.home()`). */
  visit?: Route | string;
  /** Chamado com o corpo JSON da resposta (ou `null`) depois do sucesso. */
  onSuccess?: (body: unknown) => void;
}

export interface Form<T> {
  data: T;
  setData: <K extends keyof T>(key: K, value: T[K]) => void;
  errors: FormErrors<T>;
  processing: boolean;
  isDirty: boolean;
  reset: () => void;
  /** Envia `data` como JSON. Devolve `true` no sucesso. */
  submit: (options?: SubmitOptions) => Promise<boolean>;
}

/**
 * Formulário ligado a uma action: envia JSON com o token contra CSRF e mostra os erros de
 * validação (`422 application/problem+json`) em `errors`, campo a campo.
 */
export function useForm<T extends object>(route: Route, initial: T): Form<T> {
  const initialRef = useRef(initial);
  const [data, setAll] = useState<T>(initial);
  const [errors, setErrors] = useState<FormErrors<T>>({});
  const [processing, setProcessing] = useState(false);
  const [isDirty, setDirty] = useState(false);

  const setData = useCallback(<K extends keyof T>(key: K, value: T[K]) => {
    setAll((current) => ({ ...current, [key]: value }));
    setDirty(true);
  }, []);

  const reset = useCallback(() => {
    setAll(initialRef.current);
    setErrors({});
    setDirty(false);
  }, []);

  const submit = useCallback(
    async (options: SubmitOptions = {}) => {
      setProcessing(true);
      try {
        const headers: Record<string, string> = {
          Accept: "application/json",
          "Content-Type": "application/json",
        };
        // O token só vai para a própria origem, nunca para uma URL de outro site.
        const sameOrigin = new URL(route.url, window.location.href).origin === window.location.origin;
        const token = sameOrigin ? csrfToken() : undefined;
        if (token) headers["X-XSRF-TOKEN"] = token;
        const response = await fetch(route.url, {
          method: route.method.toUpperCase(),
          headers,
          body: route.method === "get" ? undefined : JSON.stringify(data),
          credentials: "same-origin",
        });
        const body = await readJson(response);
        if (!response.ok) {
          const problem = (body ?? {}) as Problem;
          const fields = (problem.errors ?? {}) as FormErrors<T>;
          const general = problem.errors ? undefined : [problem.detail ?? `Erro ${response.status}.`];
          setErrors(general ? { ...fields, _form: general } : fields);
          return false;
        }
        setErrors({});
        setDirty(false);
        options.onSuccess?.(body);
        if (options.visit) router.visit(options.visit);
        return true;
      } catch {
        setErrors({ _form: ["Não foi possível falar com o servidor. Tente de novo."] } as FormErrors<T>);
        return false;
      } finally {
        setProcessing(false);
      }
    },
    [route.url, route.method, data],
  );

  return { data, setData, errors, processing, isDirty, reset, submit };
}
