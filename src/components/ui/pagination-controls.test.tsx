import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { PaginationControls } from "./pagination-controls";

describe("PaginationControls", () => {
  it("mostra reticências visíveis no salto entre páginas", () => {
    const { container } = render(<PaginationControls page={3} totalPages={13} onPageChange={vi.fn()} label="Páginas" />);
    expect(screen.getByRole("button", { name: "Ir para página 5" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Ir para página 13" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Ir para página 6" })).not.toBeInTheDocument();
    const reticencias = container.querySelectorAll("[data-reticencias]");
    expect(reticencias).toHaveLength(1);
    expect(reticencias[0]).toHaveTextContent("…");
    expect(screen.getByText("páginas omitidas")).toBeInTheDocument();
  });

  it("marca a página atual e troca de página", () => {
    const onPageChange = vi.fn();
    render(<PaginationControls page={2} totalPages={4} onPageChange={onPageChange} label="Páginas" totalItems={35} />);
    expect(screen.getByRole("button", { name: "Página 2, atual" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByText("Mostrando 11–20 de 35")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Ir para página 3" }));
    expect(onPageChange).toHaveBeenCalledWith(3);
  });
});
