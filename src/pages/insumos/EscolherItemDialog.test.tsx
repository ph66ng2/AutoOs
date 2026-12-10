import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { EscolherItemDialog } from "./EscolherItemDialog";

const listar = vi.hoisted(() => vi.fn());
vi.mock("@/lib/db", () => ({ db: { listarProdutosPaginados: listar } }));

describe("EscolherItemDialog", () => {
  it("lê uma vez ao montar e refaz a leitura apenas com o novo filtro", async () => {
    listar.mockResolvedValue({ items: [], total: 0 });
    render(<EscolherItemDialog onOpenChange={vi.fn()} onEscolher={vi.fn()} />);

    await screen.findByText("Nenhum item cadastrado.");
    expect(listar).toHaveBeenCalledTimes(1);
    expect(listar).toHaveBeenLastCalledWith(undefined, undefined, false, 0);

    fireEvent.change(screen.getByLabelText("Buscar item para movimentar"), { target: { value: "Ribbon" } });
    await waitFor(() => expect(listar).toHaveBeenLastCalledWith("Ribbon", undefined, false, 0));
    expect(listar).toHaveBeenCalledTimes(2);
    await screen.findByText('Nenhum item com "Ribbon".');
  });
});
