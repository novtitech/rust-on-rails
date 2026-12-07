/** Rota tipada, como as funções de `@/generated/routes` devolvem. */
export interface Route {
  url: string;
  method: "get" | "post" | "put" | "patch" | "delete";
}

/**
 * O token contra CSRF da página: o servidor o grava no cookie `XSRF-TOKEN` (legível) e o
 * confere no cabeçalho `X-XSRF-TOKEN` das requisições que mudam estado.
 */
export function csrfToken(cookieName = "XSRF-TOKEN"): string | undefined {
  for (const part of document.cookie.split(";")) {
    const [name, ...value] = part.trim().split("=");
    if (name === cookieName) return decodeURIComponent(value.join("="));
  }
  return undefined;
}

/** Corpo `application/problem+json` dos erros do servidor (`422` traz `errors` por campo). */
export interface Problem {
  title?: string;
  detail?: string;
  code?: string;
  errors?: Record<string, string[]>;
}

/** Lê o corpo como JSON, se for JSON; senão, `null`. */
export async function readJson(response: Response): Promise<unknown> {
  const type = response.headers.get("content-type") ?? "";
  if (!type.includes("json")) return null;
  try {
    return await response.json();
  } catch {
    return null;
  }
}
