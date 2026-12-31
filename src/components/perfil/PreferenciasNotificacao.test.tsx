import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const m = vi.hoisted(() => ({ salvar: vi.fn() }));
vi.mock("@/lib/db", () => ({ db: { salvarAvisosDesligados: m.salvar } }));

import { PreferenciasNotificacao } from "./PreferenciasNotificacao";

describe("PreferenciasNotificacao", () => {
  beforeEach(() => {
    m.salvar.mockReset().mockImplementation(async (tipos: string[]) => tipos);
  });

  it("desligar um tipo salva na hora e recarrega o perfil; religar tira da lista", async () => {
    const user = userEvent.setup();
    const onSaved = vi.fn();
    render(<PreferenciasNotificacao desligados={["portal"]} onSaved={onSaved} />);
    expect(screen.getByRole("switch", { name: "Respostas do Portal do Cliente" })).not.toBeChecked();
    expect(screen.getByRole("switch", { name: "Venda de insumos aprovada" })).toBeChecked();
    await user.click(screen.getByRole("switch", { name: "Estoque baixo" }));
    await waitFor(() => expect(m.salvar).toHaveBeenLastCalledWith(["portal", "estoque-baixo"]));
    expect(onSaved).toHaveBeenCalled();
    await user.click(screen.getByRole("switch", { name: "Respostas do Portal do Cliente" }));
    await waitFor(() => expect(m.salvar).toHaveBeenLastCalledWith(["estoque-baixo"]));
  });

  it("se salvar falha, a marca volta e o erro aparece", async () => {
    const user = userEvent.setup();
    m.salvar.mockRejectedValue(new Error("Sem conexão"));
    render(<PreferenciasNotificacao desligados={[]} onSaved={vi.fn()} />);
    await user.click(screen.getByRole("switch", { name: "Nova OS para mim" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Sem conexão");
    expect(screen.getByRole("switch", { name: "Nova OS para mim" })).toBeChecked();
  });
});
