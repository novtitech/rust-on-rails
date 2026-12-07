// GERADO por `rors contracts` (Rust on Rails): não edite. Mude os tipos Rust e gere de novo.

/** Métodos aceitos por `<Link href>`, `router.visit` e `useForm`. */
export type Method = "get" | "post" | "put" | "patch" | "delete";

export interface Route {
  url: string;
  method: Method;
}

/** Rotas `HEAD` e `OPTIONS`: não servem para navegar nem para formulários. */
export interface OtherRoute {
  url: string;
  method: "head" | "options";
}

export type Query = Record<string, string | number | boolean | null | undefined>;

function url(path: string, query?: Query): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query ?? {})) {
    if (value !== null && value !== undefined) params.append(key, String(value));
  }
  const search = params.toString();
  return search ? `${path}?${search}` : path;
}

const param = (value: string | number): string => {
  const text = String(value);
  if (text === "" || text === "." || text === "..") throw new Error(`parâmetro de rota inválido: "${text}"`);
  return encodeURIComponent(text);
};

export const routes = {
  accounts: {
    change_password: (query?: Query): Route => ({ url: url(`/password`, query), method: "put" }),
    forgot_password_page: (query?: Query): Route => ({ url: url(`/password/reset/new`, query), method: "get" }),
    me: (query?: Query): Route => ({ url: url(`/me`, query), method: "get" }),
    request_password_reset: (query?: Query): Route => ({ url: url(`/password/reset`, query), method: "post" }),
    reset_password: (query?: Query): Route => ({ url: url(`/password/reset`, query), method: "put" }),
    reset_password_page: (query?: Query): Route => ({ url: url(`/password/reset/edit`, query), method: "get" }),
    sign_in: (query?: Query): Route => ({ url: url(`/session`, query), method: "post" }),
    sign_in_page: (query?: Query): Route => ({ url: url(`/session/new`, query), method: "get" }),
    sign_out: (query?: Query): Route => ({ url: url(`/session`, query), method: "delete" }),
    sign_up: (query?: Query): Route => ({ url: url(`/registration`, query), method: "post" }),
    sign_up_page: (query?: Query): Route => ({ url: url(`/registration/new`, query), method: "get" }),
  },
  cart: {
    add: (query?: Query): Route => ({ url: url(`/cart/items`, query), method: "post" }),
    remove: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/cart/items/${param(params["id"])}`, query), method: "delete" }),
    show: (query?: Query): Route => ({ url: url(`/cart`, query), method: "get" }),
    update: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/cart/items/${param(params["id"])}`, query), method: "patch" }),
  },
  categories: {
    create: (query?: Query): Route => ({ url: url(`/categories`, query), method: "post" }),
    delete: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/categories/${param(params["id"])}`, query), method: "delete" }),
    edit: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/categories/${param(params["id"])}/edit`, query), method: "get" }),
    index: (query?: Query): Route => ({ url: url(`/categories`, query), method: "get" }),
    new: (query?: Query): Route => ({ url: url(`/categories/new`, query), method: "get" }),
    show: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/categories/${param(params["id"])}`, query), method: "get" }),
    update: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/categories/${param(params["id"])}`, query), method: "patch" }),
  },
  home: {
    index: (query?: Query): Route => ({ url: url(`/`, query), method: "get" }),
  },
  orders: {
    create: (query?: Query): Route => ({ url: url(`/orders`, query), method: "post" }),
    index: (query?: Query): Route => ({ url: url(`/orders`, query), method: "get" }),
    show: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/orders/${param(params["id"])}`, query), method: "get" }),
  },
  products: {
    create: (query?: Query): Route => ({ url: url(`/products`, query), method: "post" }),
    delete: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/products/${param(params["id"])}`, query), method: "delete" }),
    edit: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/products/${param(params["id"])}/edit`, query), method: "get" }),
    index: (query?: Query): Route => ({ url: url(`/products`, query), method: "get" }),
    new: (query?: Query): Route => ({ url: url(`/products/new`, query), method: "get" }),
    show: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/products/${param(params["id"])}`, query), method: "get" }),
    update: (params: { "id": string | number }, query?: Query): Route => ({ url: url(`/products/${param(params["id"])}`, query), method: "patch" }),
  },
} as const;
