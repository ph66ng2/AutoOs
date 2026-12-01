import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import type { ReactNode } from "react";
import ClienteEquipamentos from "./ClienteEquipamentos";

const dbMocks = vi.hoisted(() => ({
  listarHistoricoEquipamentosCliente: vi.fn(),
  listarPassagensHistoricoCliente: vi.fn(),
}));
vi.mock("@/lib/db", () => ({ db: dbMocks }));
vi.mock("@/hooks/useSensitiveAccess", () => ({
  useSensitiveAccess: () => ({ status: { active_empresa_id: 1, active_profile_id: 1 } }),
  SensitiveRoute: ({ children }: { children: ReactNode }) => children,
}));

const aparelho = (id: number) => ({
  chave: `serial:ZT-${id}`, serial: `ZT-${id}`, marca: "Zebra", modelo: "ZT411",
  passagens: 30, servicos_feitos: 3, ultima_movimentacao: "2025-02-01", status_atual: "RECEBIDO",
});
const historico = {
  nome: "Oficina do Porto", total_aparelhos: 26, total_os: 90, total_servicos: 12,
  total_filtrado: 26, pagina: 1, por_pagina: 25,
  aparelhos: Array.from({ length: 25 }, (_, i) => aparelho(i + 1)),
};

function renderPagina() {
  return render(
    <MemoryRouter initialEntries={["/clientes/7/equipamentos"]}>
      <Routes>
        <Route path="/clientes/:id/equipamentos" element={<ClienteEquipamentos />} />
        <Route path="/equipamentos/:id" element={<p>Detalhes da OS aberta</p>} />
      </Routes>
    </MemoryRouter>,
  );
}

describe("ClienteEquipamentos", () => {
  beforeEach(() => {
    sessionStorage.clear();
    vi.resetAllMocks();
  });

  it("exibe os totais gerais, pagina aparelhos e busca em todo o histórico", async () => {
    dbMocks.listarHistoricoEquipamentosCliente
      .mockResolvedValueOnce(historico)
      .mockResolvedValueOnce({ ...historico, pagina: 2, aparelhos: [aparelho(26)] })
      .mockResolvedValueOnce({ ...historico, total_filtrado: 1, aparelhos: [aparelho(26)] });
    renderPagina();

    expect(await screen.findByRole("heading", { name: "Equipamentos de Oficina do Porto" })).toBeInTheDocument();
    expect(screen.getByText("26 equipamentos · 90 passagens pela assistência · 12 serviços feitos")).toBeInTheDocument();
    expect(screen.getByText("Mostrando 1–25 de 26")).toBeInTheDocument();
    expect(screen.queryByText("ZT-26")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Ir para página 2" }));
    expect(await screen.findByText("Mostrando 26–26 de 26")).toBeInTheDocument();
    expect(dbMocks.listarHistoricoEquipamentosCliente).toHaveBeenLastCalledWith(7, 2, "");
    expect(screen.getByText("ZT-26")).toBeInTheDocument();

    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "ZT-26" } });
    await waitFor(() => expect(dbMocks.listarHistoricoEquipamentosCliente).toHaveBeenLastCalledWith(7, 1, "ZT-26"));
    expect(await screen.findByText("ZT-26")).toBeInTheDocument();
    expect(screen.getByText("26 equipamentos · 90 passagens pela assistência · 12 serviços feitos")).toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Páginas de equipamentos" })).not.toBeInTheDocument();
  });

  it("carrega passagens só ao abrir, pagina 25 por vez e abre o detalhe da OS", async () => {
    dbMocks.listarHistoricoEquipamentosCliente.mockResolvedValue({ ...historico, aparelhos: [aparelho(1)] });
    dbMocks.listarPassagensHistoricoCliente
      .mockResolvedValueOnce({ pagina: 1, por_pagina: 25, total: 30, passagens: [{ id: 30, status: "RECEBIDO", data_entrada: "2025-02-01" }] })
      .mockResolvedValueOnce({ pagina: 2, por_pagina: 25, total: 30, passagens: [{ id: 5, status: "ENTREGUE", data_entrada: "2025-01-01" }] });
    renderPagina();

    const botao = await screen.findByRole("button", { name: /ZT-1/ });
    expect(botao).toHaveAttribute("aria-expanded", "false");
    expect(dbMocks.listarPassagensHistoricoCliente).not.toHaveBeenCalled();
    fireEvent.click(botao);
    expect(botao).toHaveAttribute("aria-expanded", "true");
    expect(await screen.findByRole("button", { name: /OS 30/ })).toBeInTheDocument();
    expect(dbMocks.listarPassagensHistoricoCliente).toHaveBeenLastCalledWith(7, "serial:ZT-1", 1);

    const paginacao = screen.getByRole("navigation", { name: "Páginas de passagens" });
    expect(within(paginacao).getByText("Mostrando 1–25 de 30")).toBeInTheDocument();
    fireEvent.click(within(paginacao).getByRole("button", { name: "Ir para página 2" }));
    fireEvent.click(await screen.findByRole("button", { name: /OS 5/ }));
    expect(dbMocks.listarPassagensHistoricoCliente).toHaveBeenLastCalledWith(7, "serial:ZT-1", 2);
    expect(await screen.findByText("Detalhes da OS aberta")).toBeInTheDocument();
  });

  it.each([
    [0, "Este cliente ainda não trouxe equipamentos"],
    [26, "Nenhum equipamento encontrado"],
  ])("mostra o estado vazio com %i aparelhos no histórico", async (total, mensagem) => {
    dbMocks.listarHistoricoEquipamentosCliente.mockResolvedValue({
      ...historico, total_aparelhos: total, total_filtrado: 0, aparelhos: [],
    });
    renderPagina();
    expect(await screen.findByText(mensagem)).toBeInTheDocument();
  });
});
