import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { EstadoVazio } from "./estado-vazio";

describe("EstadoVazio", () => {
  it("vazio inicial: título, apoio e ação, sem botão de limpar", () => {
    render(
      <EstadoVazio
        titulo="Nenhum cliente cadastrado"
        descricao="Cadastre o primeiro cliente."
        acao={<button type="button">Novo cliente</button>}
        onLimpar={vi.fn()}
      />,
    );
    expect(screen.getByText("Nenhum cliente cadastrado")).toBeInTheDocument();
    expect(screen.getByText("Cadastre o primeiro cliente.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Novo cliente" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Limpar/ })).not.toBeInTheDocument();
  });

  it("vazio por filtro: outro título e botão de limpar, sem a ação inicial", () => {
    const onLimpar = vi.fn();
    render(
      <EstadoVazio
        titulo="Nenhum cliente cadastrado"
        acao={<button type="button">Novo cliente</button>}
        filtrado
        tituloFiltrado="Nenhum cliente encontrado"
        rotuloLimpar="Limpar busca"
        onLimpar={onLimpar}
      />,
    );
    expect(screen.getByText("Nenhum cliente encontrado")).toBeInTheDocument();
    expect(screen.queryByText("Nenhum cliente cadastrado")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Novo cliente" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Limpar busca" }));
    expect(onLimpar).toHaveBeenCalledTimes(1);
  });
});
