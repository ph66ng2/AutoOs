import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

const mocks = vi.hoisted(() => ({
  db: {
    listarGastosFixos: vi.fn(),
    listarGastosVariaveis: vi.fn(),
    resumoFinancasAno: vi.fn(),
    carregarFinancas: vi.fn(),
    salvarExportacaoCsv: vi.fn(),
  },
  success: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@/lib/db", () => ({ db: mocks.db }));
vi.mock("@/hooks/useSensitiveAccess", () => ({ useSensitiveAccess: () => ({ ensureSensitiveAccess: vi.fn().mockResolvedValue(true) }) }));
vi.mock("@/hooks/useNotification", () => ({ useNotification: () => ({ error: vi.fn(), success: mocks.success, warning: vi.fn() }) }));
vi.mock("recharts", async (original) => {
  const real = await original<typeof import("recharts")>();
  return { ...real, ResponsiveContainer: ({ children }: { children: React.ReactNode }) => <div style={{ width: 800, height: 300 }}>{children}</div> };
});

import Gastos from "./Gastos";
import { distribuirMudancas } from "@/lib/ao-vivo";

const fixos = [
  { id: 1, nome: "Folha", valor: 4800, vencimento_dia: 5, categoria: "Folha", ativo: true },
  { id: 2, nome: "Aluguel da loja", valor: 3200, vencimento_dia: 10, categoria: "Aluguel", ativo: true },
];
const variaveis = [
  { id: 11, descricao: "Etiquetas", valor: 2000, data: "2026-11-09", categoria: "Fornecedores" },
];

/** Resposta de resumo_financas_ano: os 24 meses, com os valores informados por "AAAA-M". */
function anoFinancas(ano: number, valores: Record<string, { faturado?: number | null; variavel?: number }>) {
  return [ano - 1, ano].flatMap((a) => Array.from({ length: 12 }, (_, i) => {
    const v = valores[`${a}-${i + 1}`] ?? {};
    return { ano: a, mes: i + 1, faturado: v.faturado === undefined ? 0 : v.faturado, variavel: v.variavel ?? 0 };
  }));
}

beforeAll(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-11-18T12:00:00"));
  HTMLElement.prototype.hasPointerCapture = () => false;
  HTMLElement.prototype.scrollIntoView = () => undefined;
});
afterAll(() => vi.useRealTimers());

beforeEach(() => {
  vi.clearAllMocks();
  mocks.db.listarGastosFixos.mockResolvedValue(fixos);
  mocks.db.listarGastosVariaveis.mockResolvedValue(variaveis);
  mocks.db.resumoFinancasAno.mockImplementation(async (ano: number) => anoFinancas(ano, {
    "2026-10": { faturado: 9000, variavel: 1000 },
    "2026-11": { faturado: 12000, variavel: 2000 },
  }));
  // A leitura única devolve o mesmo que as três avulsas.
  mocks.db.carregarFinancas.mockImplementation(async (mes: number, ano: number) => ({
    fixos: await mocks.db.listarGastosFixos(),
    variaveis: await mocks.db.listarGastosVariaveis(mes, ano),
    meses: await mocks.db.resumoFinancasAno(ano),
  }));
  mocks.db.salvarExportacaoCsv.mockResolvedValue("/tmp/x.csv");
});

describe("Finanças (fase 8)", () => {
  it("abre com uma leitura só (fixos, variáveis do mês e o ano)", async () => {
    render(<Gastos />);
    const fixosCartao = await screen.findByRole("region", { name: "Gastos fixos" });
    await waitFor(() => expect(fixosCartao).toHaveTextContent(/R\$\s*8\.000,00/));
    expect(mocks.db.carregarFinancas).toHaveBeenCalledTimes(1);
    expect(mocks.db.carregarFinancas).toHaveBeenCalledWith(11, 2026);
  });

  it("números do mês com dado real: fixos, variáveis da lista, saldo e maior categoria", async () => {
    render(<Gastos />);
    const fixosCartao = await screen.findByRole("region", { name: "Gastos fixos" });
    await waitFor(() => expect(fixosCartao).toHaveTextContent(/R\$\s*8\.000,00/));
    expect(fixosCartao).toHaveTextContent("2 gastos fixos no mês");
    expect(screen.getByRole("region", { name: "Gastos variáveis" })).toHaveTextContent(/R\$\s*2\.000,00/);
    const saldo = screen.getByRole("region", { name: "Saldo do mês" });
    // 12.000 faturado − 10.000 gastos; outubro: 9.000 − (8.000 + 1.000) = 0.
    await waitFor(() => expect(saldo).toHaveTextContent(/\+R\$\s*2\.000,00/));
    expect(saldo).toHaveTextContent(/vs\. outubro/);
    const maior = screen.getByRole("region", { name: "Maior categoria" });
    expect(maior).toHaveTextContent("Folha");
    expect(maior).toHaveTextContent("48% dos gastos");
    expect(screen.getByRole("heading", { name: "Peso no faturamento" }).closest("section")).toHaveTextContent("83% em gastos");
  });

  it("atualiza gastos e saldo ao vivo com leituras em segundo plano", async () => {
    render(<Gastos />);
    const saldo = screen.getByRole("region", { name: "Saldo do mês" });
    await waitFor(() => expect(saldo).toHaveTextContent(/\+R\$\s*2\.000,00/));

    mocks.db.resumoFinancasAno.mockClear();
    mocks.db.carregarFinancas.mockClear();
    mocks.db.listarGastosFixos.mockClear();
    mocks.db.listarGastosFixos.mockResolvedValueOnce([{ ...fixos[0], valor: 8500 }]);
    await act(async () => distribuirMudancas([{ tabela: "gastos_fixos", id: null, referencia: null, operacao: "U" }]));
    // Só os fixos mudaram: só a lista deles, em segundo plano.
    expect(mocks.db.listarGastosFixos).toHaveBeenCalledTimes(1);
    expect(mocks.db.listarGastosFixos).toHaveBeenLastCalledWith(true);
    expect(mocks.db.resumoFinancasAno).not.toHaveBeenCalled();
    expect(mocks.db.carregarFinancas).not.toHaveBeenCalled();
    expect(saldo).toHaveTextContent(/\+R\$\s*1\.500,00/);

    mocks.db.listarGastosFixos.mockResolvedValueOnce([{ ...fixos[0], valor: 8500 }]);
    mocks.db.listarGastosVariaveis.mockResolvedValueOnce([{ ...variaveis[0], valor: 3000 }]);
    await act(async () => distribuirMudancas([{ tabela: "gastos_variaveis", id: null, referencia: null, operacao: "I" }]));
    // Variáveis mudam a lista do mês e o ano: uma leitura única em segundo plano.
    expect(mocks.db.carregarFinancas).toHaveBeenCalledTimes(1);
    expect(mocks.db.carregarFinancas).toHaveBeenLastCalledWith(11, 2026, true);
    expect(saldo).toHaveTextContent(/\+R\$\s*500,00/);

    mocks.db.carregarFinancas.mockClear();
    mocks.db.resumoFinancasAno.mockClear();
    await act(async () => distribuirMudancas([{ tabela: "equipamentos", id: 7, referencia: null, operacao: "U" }]));
    expect(mocks.db.resumoFinancasAno).toHaveBeenCalledTimes(1);
    expect(mocks.db.resumoFinancasAno).toHaveBeenLastCalledWith(2026, true);
    expect(mocks.db.carregarFinancas).not.toHaveBeenCalled();
  });

  it("identifica o mês de corte do faturamento acumulado", async () => {
    const usuario = userEvent.setup();
    render(<Gastos />);
    const painel = screen.getByRole("region", { name: "Faturamento e gastos" });
    expect(within(painel).getByText("Faturado no ano (até novembro)")).toBeInTheDocument();
    await waitFor(() => expect(mocks.db.carregarFinancas).toHaveBeenCalledTimes(1));
    mocks.db.listarGastosVariaveis.mockClear();

    await usuario.click(screen.getByRole("combobox", { name: "Mês" }));
    await usuario.click(await screen.findByRole("option", { name: "Outubro, 2026" }));

    expect(within(painel).getByText("Faturado no ano (até outubro)")).toBeInTheDocument();
    // Mesmo ano: só a lista do mês.
    await waitFor(() => expect(mocks.db.listarGastosVariaveis).toHaveBeenCalledWith(10, 2026));
    expect(mocks.db.carregarFinancas).toHaveBeenCalledTimes(1);

    await usuario.click(screen.getByRole("combobox", { name: "Mês" }));
    await usuario.click(await screen.findByRole("option", { name: "Dezembro, 2025" }));
    // Outro ano: a leitura única de novo.
    await waitFor(() => expect(mocks.db.carregarFinancas).toHaveBeenLastCalledWith(12, 2025));
    expect(mocks.db.carregarFinancas).toHaveBeenCalledTimes(2);
  });

  it("perfil sem empresa ativa: variáveis do ano aparecem, saldo fica indisponível", async () => {
    mocks.db.resumoFinancasAno.mockImplementation(async (ano: number) =>
      anoFinancas(ano, { "2026-11": { faturado: null, variavel: 2000 }, "2026-10": { faturado: null } }).map((m) => ({ ...m, faturado: null })));
    render(<Gastos />);
    const saldo = await screen.findByRole("region", { name: "Saldo do mês" });
    await waitFor(() => expect(saldo).toHaveTextContent("Indisponível"));
    expect(await screen.findByText("Não foi possível carregar o faturado.")).toBeInTheDocument();
  });

  it("saldo e peso ficam indisponíveis se o faturado do ano não carrega", async () => {
    mocks.db.resumoFinancasAno.mockRejectedValue(new Error("rede"));
    render(<Gastos />);
    const saldo = await screen.findByRole("region", { name: "Saldo do mês" });
    await waitFor(() => expect(saldo).toHaveTextContent("Indisponível"));
    expect(saldo).not.toHaveTextContent(/10\.000,00/);
    expect(screen.getByRole("heading", { name: "Peso no faturamento" }).closest("section")).toHaveTextContent("Indisponível");
  });

  it("o olho oculta os valores; Ver todas abre a lista completa", async () => {
    const usuario = userEvent.setup();
    render(<Gastos />);
    const fixosCartao = await screen.findByRole("region", { name: "Gastos fixos" });
    await waitFor(() => expect(fixosCartao).toHaveTextContent(/8\.000,00/));
    await usuario.click(screen.getByRole("button", { name: "Ocultar valores" }));
    expect(fixosCartao).toHaveTextContent("R$ •••••");
    expect(fixosCartao).not.toHaveTextContent(/8\.000,00/);
    await usuario.click(screen.getByRole("button", { name: "Ver todas" }));
    const janela = await screen.findByRole("dialog");
    expect(within(janela).getByText("Etiquetas")).toBeInTheDocument();
    expect(janela).not.toHaveTextContent(/4\.800,00|3\.200,00|2\.000,00/);
    expect(within(janela).getAllByText("R$ •••••")).toHaveLength(3);
  });

  it("Recarregar busca de novo o gráfico anual", async () => {
    const usuario = userEvent.setup();
    render(<Gastos />);
    await screen.findByRole("region", { name: "Gastos fixos" });
    await waitFor(() => expect(mocks.db.carregarFinancas).toHaveBeenCalledTimes(1));
    await usuario.click(screen.getByRole("button", { name: "Recarregar" }));
    await waitFor(() => expect(mocks.db.carregarFinancas).toHaveBeenCalledTimes(2));
  });

  it("não exporta enquanto os lançamentos do mês ainda carregam", async () => {
    let liberar!: () => void;
    const espera = new Promise<void>((resolve) => { liberar = resolve; });
    mocks.db.carregarFinancas.mockImplementationOnce(async (mes: number, ano: number) => {
      await espera;
      return { fixos, variaveis, meses: await mocks.db.resumoFinancasAno(ano) };
    });
    render(<Gastos />);
    expect(screen.getByRole("button", { name: "Baixar lançamentos do mês (CSV)" })).toBeDisabled();
    expect(mocks.db.salvarExportacaoCsv).not.toHaveBeenCalled();
    liberar();
    await waitFor(() => expect(screen.getByRole("button", { name: "Baixar lançamentos do mês (CSV)" })).toBeEnabled());
  });

  it("baixa os lançamentos do mês em CSV", async () => {
    const usuario = userEvent.setup();
    render(<Gastos />);
    await screen.findByRole("region", { name: "Gastos fixos" });
    await usuario.click(screen.getByRole("button", { name: "Baixar lançamentos do mês (CSV)" }));
    await waitFor(() => expect(mocks.db.salvarExportacaoCsv).toHaveBeenCalled());
    const [bytes, nome] = mocks.db.salvarExportacaoCsv.mock.calls[0];
    expect(nome).toBe("financas-2026-11.csv");
    expect(mocks.success).toHaveBeenCalledWith("Finanças", "Lançamentos salvos em /tmp/x.csv.");
    const texto = new TextDecoder().decode(new Uint8Array(bytes));
    expect(texto).toContain('"variável","Etiquetas","Fornecedores","2026-11-09","2000.00"');
  });
});
