import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Equipamento } from "@/types";

const m = vi.hoisted(() => ({ baixarOrdens: vi.fn(), success: vi.fn(), marcarPronto: vi.fn(), avisarPronto: vi.fn(), ensure: vi.fn(), abrirUrl: vi.fn(), buscarEquipamento: vi.fn(), solicitarAvisoProntoGrupo: vi.fn() }));
vi.mock("@/hooks/useAcoesEmLote", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/hooks/useAcoesEmLote")>()),
  useAcoesEmLote: () => ({ exportar: vi.fn(), baixarOrdens: m.baixarOrdens, avisarPronto: m.avisarPronto, moverEtapa: vi.fn(), marcarPronto: m.marcarPronto }),
}));
vi.mock("@/hooks/useSensitiveAccess", () => ({ useSensitiveAccess: () => ({ ensureSensitiveAccess: m.ensure }) }));
vi.mock("@/lib/db", () => ({ db: { buscarEquipamento: m.buscarEquipamento, solicitarAvisoProntoGrupo: m.solicitarAvisoProntoGrupo, abrirUrl: (url: string) => { m.abrirUrl(url); return Promise.resolve(); } } }));
vi.mock("@/hooks/useNotification", () => ({ useNotification: () => ({ success: m.success, warning: vi.fn(), error: vi.fn() }) }));

import { AcoesEmLote, type RelatorioLote } from "./AcoesEmLote";

const eq = (id: number) => ({ id, status: "RECEBIDO", marca: "Zebra", modelo: "ZD", serial_number: `S${id}`, data_entrada: "2026-11-01" }) as Equipamento;
const ordemPronta = (id: number, cliente_id: number, cliente_nome: string, tel: string) =>
  ({ ...eq(id), status: "PRONTO", empresa_id: 7, cliente_id, cliente_nome, responsavel_nome: "Ana", responsavel_telefone: tel }) as Equipamento;

beforeEach(() => vi.clearAllMocks());


function Pagina({ onConcluido, itens = [eq(1), eq(2)] }: { onConcluido: (ids: number[], recarregar?: boolean) => void; itens?: Equipamento[] }) {
  const [ocupado, setOcupado] = useState(false);
  const [relatorio, setRelatorio] = useState<RelatorioLote | null>(null);
  return (
    <AcoesEmLote
      selecionados={itens}
      ocupado={ocupado}
      onOcupadoChange={setOcupado}
      relatorio={relatorio}
      onRelatorioChange={setRelatorio}
      onLimpar={vi.fn()}
      onConcluido={(ids, recarregar) => onConcluido(ids, recarregar)}
    />
  );
}

describe("AcoesEmLote", () => {
  it("mostra a lista inteira de falhas (nunca corta) e mantém só as que falharam", async () => {
    const user = userEvent.setup();
    const falhas = Array.from({ length: 8 }, (_, i) => `OS #${i + 1}: sem modelo`);
    m.baixarOrdens.mockResolvedValue({ feitos: 2, falhas, idsComFalha: [1, 2, 3, 4, 5, 6, 7, 8], ignoradas: 0 });
    const onConcluido = vi.fn();
    render(<Pagina onConcluido={onConcluido} />);
    await user.click(screen.getByRole("button", { name: /Baixar OS/ }));
    const painel = await screen.findByRole("alert");
    expect(painel).toHaveTextContent("8 OS não deram certo");
    expect(painel).toHaveTextContent("OS #8: sem modelo");
    expect(onConcluido).toHaveBeenCalledWith([1, 2, 3, 4, 5, 6, 7, 8], false);
    expect(m.success).not.toHaveBeenCalled();
  });

  it("enquanto um lote roda, os botões ficam travados", async () => {
    const user = userEvent.setup();
    let terminar: (v: unknown) => void = () => undefined;
    m.baixarOrdens.mockReturnValue(new Promise((resolver) => { terminar = resolver; }));
    render(<Pagina onConcluido={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: /Baixar OS/ }));
    expect(screen.getByText("Processando…")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Exportar/ })).toBeDisabled();
    terminar({ feitos: 2, falhas: [], idsComFalha: [], ignoradas: 0 });
    await waitFor(() => expect(screen.getByRole("button", { name: /Exportar/ })).toBeEnabled());
  });

  it("marcar pronto: confirma, não pede PIN nem envia aviso (WhatsApp desligado) e recarrega a lista", async () => {
    const user = userEvent.setup();
    m.marcarPronto.mockResolvedValue({ feitos: 2, falhas: [], idsComFalha: [], ignoradas: 1 });
    const onConcluido = vi.fn();
    const itens = [{ ...eq(1), status: "EM_MANUTENCAO" }, { ...eq(2), status: "EM_MANUTENCAO" }, eq(3)] as Equipamento[];
    render(<Pagina onConcluido={onConcluido} itens={itens} />);
    await user.click(screen.getByRole("button", { name: "Marcar Pronto (2)" }));
    expect(await screen.findByText(/Nenhum aviso é enviado agora/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Marcar Pronto" }));
    await waitFor(() => expect(m.marcarPronto).toHaveBeenCalledWith(itens));
    expect(m.ensure).not.toHaveBeenCalled();
    expect(m.avisarPronto).not.toHaveBeenCalled();
    expect(m.success).toHaveBeenCalledWith("Equipamentos", "2 OS marcadas como Pronto · 1 OS não se aplica", "Marcar como Pronto");
    expect(onConcluido).toHaveBeenCalledWith([], true);
  });

  it("avisos por cliente: empresas X e Y em mensagens separadas, sem envio pela integração", async () => {
    const user = userEvent.setup();
    const itens = [ordemPronta(1, 10, "Empresa X", "71991111111"), ordemPronta(2, 10, "Empresa X", "71991111111"), ordemPronta(3, 20, "Empresa Y", "71991111111")];
    m.buscarEquipamento.mockImplementation(async (id: number) => itens.find((eq) => eq.id === id));
    render(<Pagina onConcluido={vi.fn()} itens={itens} />);
    await user.click(screen.getByRole("button", { name: /Avisos por cliente/ }));
    const lista = await screen.findByRole("list", { name: "Avisos agrupados" });
    const avisos = within(lista).getAllByRole("listitem");
    expect(avisos).toHaveLength(2);
    expect(avisos[0]).toHaveTextContent("Empresa X");
    expect(avisos[0]).toHaveTextContent("OS #1");
    expect(avisos[0]).toHaveTextContent("OS #2");
    expect(avisos[0]).not.toHaveTextContent("OS #3");
    expect(avisos[1]).toHaveTextContent("Empresa Y");
    expect(avisos[1]).not.toHaveTextContent("OS #1");
    await user.click(within(avisos[1]).getByRole("button", { name: /Abrir no WhatsApp/ }));
    await waitFor(() => expect(m.abrirUrl).toHaveBeenCalledWith(expect.stringMatching(/^https:\/\/wa\.me\/5571991111111\?text=.*OS%20%233/)));
    expect(m.avisarPronto).not.toHaveBeenCalled();
    expect(m.solicitarAvisoProntoGrupo).not.toHaveBeenCalled();
    expect(m.ensure).not.toHaveBeenCalled();
  });

  it("envia uma única solicitação para as duas OS do mesmo cliente", async () => {
    const user = userEvent.setup();
    const itens = [ordemPronta(1, 10, "Empresa X", "71991111111"), ordemPronta(2, 10, "Empresa X", "71991111111")];
    m.buscarEquipamento.mockImplementation(async (id: number) => itens.find((eq) => eq.id === id));
    m.ensure.mockResolvedValue(true);
    m.solicitarAvisoProntoGrupo.mockResolvedValue({ estado: "ENVIADA" });
    render(<Pagina onConcluido={vi.fn()} itens={itens} />);
    await user.click(screen.getByRole("button", { name: /Avisos por cliente/ }));
    await user.click(await screen.findByRole("button", { name: "Enviar pelo AutoOS" }));
    expect(await screen.findByText("Aviso aceito pelo WhatsApp.")).toBeInTheDocument();
    expect(m.solicitarAvisoProntoGrupo).toHaveBeenCalledExactlyOnceWith({
      equipamentos: [{ id: 1 }, { id: 2 }], cliente_id: 10, telefone: "(71) 99111-1111",
    });
    expect(screen.getByRole("button", { name: "Enviar pelo AutoOS" })).toBeDisabled();
  });

  it("após falha definitiva oferece Tentar novamente e pede retentativa explícita", async () => {
    const user = userEvent.setup();
    const itens = [ordemPronta(1, 10, "Empresa X", "71991111111")];
    m.buscarEquipamento.mockImplementation(async (id: number) => itens.find((eq) => eq.id === id));
    m.ensure.mockResolvedValue(true);
    m.solicitarAvisoProntoGrupo
      .mockResolvedValueOnce({ estado: "FALHOU", mensagem: "Evolution recusou" })
      .mockResolvedValueOnce({ estado: "ENVIADA" });
    render(<Pagina onConcluido={vi.fn()} itens={itens} />);
    await user.click(screen.getByRole("button", { name: /Avisos por cliente/ }));
    await user.click(await screen.findByRole("button", { name: "Enviar pelo AutoOS" }));
    expect(await screen.findByText("Evolution recusou")).toBeInTheDocument();
    expect(m.solicitarAvisoProntoGrupo.mock.calls[0][0]).not.toHaveProperty("retentar");
    await user.click(screen.getByRole("button", { name: "Copiar texto" }));
    expect(await screen.findByText("Texto copiado.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Tentar novamente" }));
    expect(await screen.findByText("Aviso aceito pelo WhatsApp.")).toBeInTheDocument();
    expect(m.solicitarAvisoProntoGrupo.mock.calls[1][0]).toMatchObject({ retentar: true });
  });

  it("atualiza a seleção antes da prévia e exclui OS já entregues", async () => {
    const user = userEvent.setup();
    const itens = [ordemPronta(1, 10, "Empresa X", "71991111111")];
    m.buscarEquipamento.mockResolvedValue({ ...itens[0], status: "ENTREGUE" });
    render(<Pagina onConcluido={vi.fn()} itens={itens} />);
    await user.click(screen.getByRole("button", { name: /Avisos por cliente/ }));
    await screen.findByText(/Nenhuma OS selecionada/);
    expect(screen.queryByRole("button", { name: "Enviar pelo AutoOS" })).not.toBeInTheDocument();
  });
});
