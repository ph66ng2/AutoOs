/**
 * Anexar nota só com PDF: o DANFE/DANFSe preenche o formulário (`ler_pdf_nota_fiscal`). O XML
 * continua mandando: com XML, o PDF nem é lido; chegando o XML depois, ele substitui o que veio do
 * PDF, menos o que foi editado à mão.
 */
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import type { DadosXmlNota, SensitivePermission } from "@/types";

const mocks = vi.hoisted(() => ({
  db: {
    listarNotasFiscais: vi.fn(),
    lerXmlNotaFiscal: vi.fn(),
    lerPdfNotaFiscal: vi.fn(),
    anexarNotaFiscal: vi.fn(),
    editarNotaFiscal: vi.fn(),
    acrescentarArquivoNotaFiscal: vi.fn(),
    excluirNotaFiscal: vi.fn(),
    abrirArquivoNotaFiscal: vi.fn(),
    baixarArquivoNotaFiscal: vi.fn(),
    listarClientes: vi.fn(),
  },
  ensure: vi.fn(),
  // Objeto estável: um status novo a cada render recarrega a tela e fecha o diálogo.
  status: { unlocked: true, active_profile_id: 1, active_empresa_id: 10 },
}));
vi.mock("@/lib/db", () => ({ db: mocks.db }));
vi.mock("@/hooks/useSensitiveAccess", () => ({
  useSensitiveAccess: () => ({
    status: mocks.status,
    ensureSensitiveAccess: mocks.ensure,
    hasPermission: (p: SensitivePermission) => ["FINANCIAL_ACTIONS", "VIEW_EXPENSES"].includes(p),
  }),
}));
vi.mock("@/hooks/useNotification", () => ({ useNotification: () => ({ error: vi.fn(), success: vi.fn(), warning: vi.fn() }) }));

import NotasFiscais from "./NotasFiscais";

// Mesmos dados das fixtures Rust (danfe_nfe_texto.txt e nfe_400_real_2026.xml).
const CHAVE = "29261211222333000181550010000002661233634670";
const DO_PDF: DadosXmlNota = {
  tipo_documento: "NFE", numero: "266", serie: "1", chave_acesso: CHAVE, valor_total: "234.00",
  data_emissao: "2026-12-16", emitente_nome: "EMITENTE EXEMPLO TECNOLOGIA LTDA", emitente_documento: "11222333000181", avisos: [],
};
const pdf = () => new File(["%PDF-1.7"], "danfe.pdf", { type: "application/pdf" });
const xml = () => new File(["<nfeProc/>"], "nf.xml", { type: "text/xml" });

async function abrirAnexar() {
  render(<MemoryRouter><NotasFiscais /></MemoryRouter>);
  await screen.findByText("Nenhuma nota fiscal ainda");
  await userEvent.click(await screen.findByRole("button", { name: "Anexar nota" }));
  const dialogo = await screen.findByRole("dialog");
  return { dialogo, seletor: within(dialogo).getByLabelText("Escolher arquivos da nota") };
}

beforeAll(() => {
  HTMLElement.prototype.hasPointerCapture = () => false;
  HTMLElement.prototype.scrollIntoView = () => undefined;
});

beforeEach(() => {
  vi.clearAllMocks();
  sessionStorage.clear();
  mocks.ensure.mockResolvedValue(true);
  mocks.db.listarNotasFiscais.mockResolvedValue({ itens: [], total: 0 });
  mocks.db.listarClientes.mockResolvedValue([]);
  mocks.db.anexarNotaFiscal.mockResolvedValue(9);
});

describe("anexar só com PDF", () => {
  it("o PDF preenche o formulário, diz de onde veio cada campo e o envio leva o PDF", async () => {
    mocks.db.lerPdfNotaFiscal.mockResolvedValue(DO_PDF);
    const { dialogo, seletor } = await abrirAnexar();
    await userEvent.upload(seletor, pdf());
    expect(await within(dialogo).findByText(/Campos preenchidos pelo PDF/)).toHaveTextContent(/vêm da chave de acesso.*vêm do texto do PDF/);
    expect(mocks.db.lerPdfNotaFiscal).toHaveBeenCalledWith(btoa("%PDF-1.7"));
    expect(mocks.db.lerXmlNotaFiscal).not.toHaveBeenCalled();
    expect(within(dialogo).getByLabelText("Número")).toHaveValue("266");
    expect(within(dialogo).getByLabelText("Chave de acesso")).toHaveValue(CHAVE);
    expect(within(dialogo).getByLabelText("Emitente")).toHaveValue("EMITENTE EXEMPLO TECNOLOGIA LTDA");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Anexar nota" }));
    await waitFor(() => expect(mocks.db.anexarNotaFiscal).toHaveBeenCalledTimes(1));
    const input = mocks.db.anexarNotaFiscal.mock.calls[0][0];
    expect(input).toMatchObject({ numero: "266", serie: "1", chave_acesso: CHAVE, valor_total: 234, data_emissao: "2026-12-16" });
    expect(input.arquivos.map((a: { nome: string }) => a.nome)).toEqual(["danfe.pdf"]);
  });

  it("com PDF e XML juntos, só o XML é lido", async () => {
    mocks.db.lerXmlNotaFiscal.mockResolvedValue({ ...DO_PDF, avisos: [] });
    const { dialogo, seletor } = await abrirAnexar();
    await userEvent.upload(seletor, [pdf(), xml()]);
    expect(await within(dialogo).findByText(/Campos preenchidos pelo XML/)).toBeInTheDocument();
    expect(mocks.db.lerPdfNotaFiscal).not.toHaveBeenCalled();
  });

  it("XML depois do PDF: o XML substitui o que veio do PDF, menos o editado à mão", async () => {
    mocks.db.lerPdfNotaFiscal.mockResolvedValue({ ...DO_PDF, valor_total: "230.00" });
    mocks.db.lerXmlNotaFiscal.mockResolvedValue({ ...DO_PDF, emitente_nome: "EMITENTE DO XML LTDA" });
    const { dialogo, seletor } = await abrirAnexar();
    await userEvent.upload(seletor, pdf());
    await within(dialogo).findByText(/Campos preenchidos pelo PDF/);
    const numero = within(dialogo).getByLabelText("Número");
    await userEvent.clear(numero);
    await userEvent.type(numero, "999");
    await userEvent.upload(seletor, xml());
    expect(await within(dialogo).findByText(/Campos preenchidos pelo XML/)).toBeInTheDocument();
    expect(within(dialogo).getByLabelText("Emitente")).toHaveValue("EMITENTE DO XML LTDA");
    expect(within(dialogo).getByLabelText("Valor total")).toHaveValue("234,00");
    expect(numero).toHaveValue("999");
  });

  it("tirando o XML, o PDF que ficou preenche", async () => {
    mocks.db.lerXmlNotaFiscal.mockResolvedValue({ ...DO_PDF, emitente_nome: "EMITENTE DO XML LTDA" });
    mocks.db.lerPdfNotaFiscal.mockResolvedValue(DO_PDF);
    const { dialogo, seletor } = await abrirAnexar();
    await userEvent.upload(seletor, [pdf(), xml()]);
    await within(dialogo).findByText(/Campos preenchidos pelo XML/);
    await userEvent.click(within(dialogo).getByRole("button", { name: "Tirar nf.xml" }));
    expect(await within(dialogo).findByText(/Campos preenchidos pelo PDF/)).toBeInTheDocument();
    expect(within(dialogo).getByLabelText("Emitente")).toHaveValue("EMITENTE EXEMPLO TECNOLOGIA LTDA");
  });

  it("tirando o XML, o PDF não passa por cima do que foi corrigido à mão", async () => {
    mocks.db.lerXmlNotaFiscal.mockResolvedValue({ ...DO_PDF, emitente_nome: "EMITENTE DO XML LTDA" });
    mocks.db.lerPdfNotaFiscal.mockResolvedValue(DO_PDF);
    const { dialogo, seletor } = await abrirAnexar();
    await userEvent.upload(seletor, [pdf(), xml()]);
    await within(dialogo).findByText(/Campos preenchidos pelo XML/);
    const numero = within(dialogo).getByLabelText("Número");
    await userEvent.clear(numero);
    await userEvent.type(numero, "999");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Tirar nf.xml" }));
    expect(await within(dialogo).findByText(/Campos preenchidos pelo PDF/)).toBeInTheDocument();
    expect(numero).toHaveValue("999");
    expect(within(dialogo).getByLabelText("Emitente")).toHaveValue("EMITENTE EXEMPLO TECNOLOGIA LTDA");
  });

  it("PDF escaneado só avisa; o operador preenche e salva", async () => {
    mocks.db.lerPdfNotaFiscal.mockRejectedValue("O PDF não tem texto para ler (parece uma imagem escaneada).");
    const { dialogo, seletor } = await abrirAnexar();
    await userEvent.upload(seletor, pdf());
    expect(await within(dialogo).findByText(/imagem escaneada\)\. Preencha os campos à mão\./)).toBeInTheDocument();
    expect(within(dialogo).getByLabelText("Número")).toHaveValue("");
    await userEvent.type(within(dialogo).getByLabelText("Número"), "77");
    await userEvent.click(within(dialogo).getByRole("button", { name: "Anexar nota" }));
    await waitFor(() => expect(mocks.db.anexarNotaFiscal).toHaveBeenCalledWith(expect.objectContaining({ numero: "77" })));
  });

  it("aviso do PDF (campo não encontrado) aparece para conferir", async () => {
    mocks.db.lerPdfNotaFiscal.mockResolvedValue({ ...DO_PDF, emitente_nome: null, avisos: ["Não encontrei no PDF: emitente. Preencha à mão."] });
    const { dialogo, seletor } = await abrirAnexar();
    await userEvent.upload(seletor, pdf());
    expect(await within(dialogo).findByText("Não encontrei no PDF: emitente. Preencha à mão.")).toBeInTheDocument();
  });
});
