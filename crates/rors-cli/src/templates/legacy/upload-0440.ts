import { type Problem, type Route, csrfToken, readJson } from "./http";

/** O arquivo guardado por uma action de upload: `key` vai para o campo `<nome>_key` (ADR 0440). */
export interface Upload {
  key: string;
  size: number;
  file_name: string | null;
  content_type: string | null;
}

/** O resultado de `uploadFile`: o `Upload` ou as mensagens de erro para mostrar no campo. */
export type UploadResult = { upload: Upload } | { errors: string[] };

/**
 * Envia `file` à action de upload `route` como `multipart/form-data`, no campo `file`, com o
 * token contra CSRF (só para a própria origem). Um erro do servidor (`413`, `422`…) volta como
 * mensagem, sem exceção.
 */
export async function uploadFile(route: Route, file: File): Promise<UploadResult> {
  const body = new FormData();
  body.append("file", file);
  const headers: Record<string, string> = { Accept: "application/json" };
  const sameOrigin = new URL(route.url, window.location.href).origin === window.location.origin;
  const token = sameOrigin ? csrfToken() : undefined;
  if (token) headers["X-XSRF-TOKEN"] = token;
  try {
    const response = await fetch(route.url, {
      method: route.method.toUpperCase(),
      headers,
      body,
      credentials: "same-origin",
    });
    const json = await readJson(response);
    if (response.ok) return { upload: json as Upload };
    const problem = (json ?? {}) as Problem;
    return { errors: [problem.detail ?? `Erro ${response.status}.`] };
  } catch {
    return { errors: ["Não foi possível enviar o arquivo. Tente de novo."] };
  }
}
