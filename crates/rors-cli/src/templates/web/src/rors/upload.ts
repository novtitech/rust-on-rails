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
 * As actions do envio direto ao bucket (ADR 0454): `start` devolve a URL assinada (ou `null`
 * fora do serviço `s3`) e `finish` confirma o arquivo enviado.
 */
export interface DirectRoutes {
  start: Route;
  finish: Route;
}

/** A resposta de `start`: o `PUT` que o navegador faz direto no bucket. */
interface DirectUpload {
  key: string;
  method: string;
  url: string;
  headers: Record<string, string>;
  size: number;
}

type Sent = { json: unknown } | { errors: string[] };

const FAILED = "Não foi possível enviar o arquivo. Tente de novo.";

/**
 * Envia `file` e devolve a chave guardada. Com `direct`, pede a `direct.start` uma URL, envia o
 * arquivo direto ao bucket, sem passar pelo servidor, e confirma em `direct.finish`. Sem
 * `direct`, ou quando o serviço não é o `s3` (`start` devolve `null`), envia à action `route`
 * como `multipart/form-data`, no campo `file`. As actions recebem o token contra CSRF (só na
 * própria origem); o bucket não recebe cookie nem token. Um erro (`409`, `413`, `422`…) volta
 * como mensagem, sem exceção.
 */
export async function uploadFile(route: Route, file: File, direct?: DirectRoutes): Promise<UploadResult> {
  try {
    if (direct) {
      const started = await send(direct.start, { file_name: file.name, size: file.size });
      if ("errors" in started) return started;
      const target = started.json as DirectUpload | null;
      if (target) {
        const put = await fetch(target.url, {
          method: target.method,
          headers: target.headers,
          body: file,
          credentials: "omit",
        });
        if (!put.ok) return { errors: [FAILED] };
        const finished = await send(direct.finish, { key: target.key });
        return "errors" in finished ? finished : { upload: finished.json as Upload };
      }
    }
    const body = new FormData();
    body.append("file", file);
    const sent = await send(route, body);
    return "errors" in sent ? sent : { upload: sent.json as Upload };
  } catch {
    return { errors: [FAILED] };
  }
}

/** Chama uma action da aplicação com `body` (JSON, ou o `FormData` como está). */
async function send(route: Route, body: FormData | Record<string, unknown>): Promise<Sent> {
  const headers: Record<string, string> = { Accept: "application/json" };
  const form = body instanceof FormData;
  if (!form) headers["Content-Type"] = "application/json";
  const sameOrigin = new URL(route.url, window.location.href).origin === window.location.origin;
  const token = sameOrigin ? csrfToken() : undefined;
  if (token) headers["X-XSRF-TOKEN"] = token;
  const response = await fetch(route.url, {
    method: route.method.toUpperCase(),
    headers,
    body: form ? body : JSON.stringify(body),
    credentials: "same-origin",
  });
  const json = await readJson(response);
  if (response.ok) return { json };
  const problem = (json ?? {}) as Problem;
  const fields = Object.values(problem.errors ?? {}).flat();
  return { errors: fields.length > 0 ? fields : [problem.detail ?? `Erro ${response.status}.`] };
}
