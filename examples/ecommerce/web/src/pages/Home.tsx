import type { HomeProps } from "../generated/contracts";
import { t } from "../generated/i18n";

export default function Home({ title, env }: HomeProps) {
  return (
    <main className="mx-auto max-w-2xl p-8">
      <h1 className="text-3xl font-bold">{title}</h1>
      <p className="mt-2 text-gray-600">{t("home-running", { env })}</p>
    </main>
  );
}
