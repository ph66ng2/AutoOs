import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { FiltroStatusMenu, statusSelecionados } from "./FiltroStatusMenu";
import { FILTRO_STATUS_GRUPOS, OPCOES_FILTRO_STATUS } from "@/pages/equipamentos/equipamentos-page-constants";

describe("FiltroStatusMenu", () => {
  it("os grupos cobrem todos os status do filtro, sem repetir", () => {
    const doMenu = FILTRO_STATUS_GRUPOS.flatMap((g) => g.opcoes.map((o) => o.value)).sort();
    const todos = OPCOES_FILTRO_STATUS.map((o) => o.value).filter((v) => v !== "TODOS").sort();
    expect(doMenu).toEqual(todos);
    expect(new Set(doMenu).size).toBe(12);
  });

  it("marcar soma na ordem do menu; desmarcar o último volta a Todos", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const { rerender } = render(<FiltroStatusMenu rotulo="Status" grupos={FILTRO_STATUS_GRUPOS} valor="PRONTO" contagens={{ PRONTO: 4, RECEBIDO: 1 }} onChange={onChange} />);
    expect(screen.getByRole("button", { name: "Status: Pronto" })).toHaveTextContent("4");
    await user.click(screen.getByRole("button", { name: "Status: Pronto" }));
    await user.click(screen.getByLabelText(/Recebido/));
    expect(onChange).toHaveBeenLastCalledWith("RECEBIDO,PRONTO");
    await user.click(screen.getByLabelText(/^Pronto/));
    expect(onChange).toHaveBeenLastCalledWith("TODOS");
    rerender(<FiltroStatusMenu rotulo="Status" grupos={FILTRO_STATUS_GRUPOS} valor="RECEBIDO,PRONTO" contagens={{ PRONTO: 4, RECEBIDO: 1 }} onChange={onChange} />);
    expect(screen.getByRole("button", { name: "Status: 2 status" })).toHaveTextContent("5");
    await user.click(screen.getByRole("button", { name: /^Todos os status/ }));
    expect(onChange).toHaveBeenLastCalledWith("TODOS");
  });

  it("aceita o valor lembrado da versão em pílulas", () => {
    expect(statusSelecionados("TODOS")).toEqual([]);
    expect(statusSelecionados(" RECEBIDO , EM_VERIFICACAO ")).toEqual(["RECEBIDO", "EM_VERIFICACAO"]);
  });
});
