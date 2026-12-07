import type { HomeProps } from "../generated/contracts";

export default function Home({ title, env }: HomeProps) {
  return (
    <main className="mx-auto max-w-2xl p-8">
      <h1 className="text-3xl font-bold">{title}</h1>
      <p className="mt-2 text-gray-600">
        Rust on Rails está funcionando no ambiente <code>{env}</code>.
      </p>
    </main>
  );
}
