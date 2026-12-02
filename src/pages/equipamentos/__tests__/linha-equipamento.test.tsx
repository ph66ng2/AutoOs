import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { CartaoEquipamento, LinhaEquipamento, type AcoesDaLinhaEquipamento, type LinhaEquipamentoProps } from "@/pages/equipamentos/LinhaEquipamento";
import type { Equipamento } from "@/types";

const eq: Equipamento = {
  id: 5,
  serial_number: "SN-5",
  marca: "HP",
  modelo: "M404",
  tipo: "LASER",
  status: "RECEBIDO",
  defeito_relatado: "Não liga",
  data_entrada: "2026-11-30",
  cliente_id: 1,
  cliente_nome: "Cliente",
};

function montar() {
  const acoes: AcoesDaLinhaEquipamento = {
    abrirDetalhes: vi.fn(),
    alternarSelecao: vi.fn(),
    cliqueDeSelecao: vi.fn(() => false),
    cliqueNoCheckbox: vi.fn(),
    renderAcoes: vi.fn(() => <button type="button">Ação</button>),
  };
  const base: LinhaEquipamentoProps = { eq, selecionado: false, destaque: undefined, versaoAcoes: "a", acoes };
  const tabela = (props: LinhaEquipamentoProps) => (
    <table><tbody><LinhaEquipamento {...props} /></tbody></table>
  );
  const resultado = render(tabela(base));
  return { acoes, base, rerender: (props: Partial<LinhaEquipamentoProps>) => resultado.rerender(tabela({ ...base, ...props })) };
}

describe("LinhaEquipamento (memoizada)", () => {
  it("mesma OS, seleção, destaque e ações: não renderiza de novo", () => {
    const { acoes, rerender } = montar();
    expect(acoes.renderAcoes).toHaveBeenCalledTimes(1);
    rerender({});
    expect(acoes.renderAcoes).toHaveBeenCalledTimes(1);
  });

  it("renderiza de novo quando muda a OS, a seleção, o destaque ou o estado das ações", () => {
    const { acoes, rerender } = montar();
    rerender({ eq: { ...eq, status: "EM_VERIFICACAO" } });
    expect(acoes.renderAcoes).toHaveBeenCalledTimes(2);
    rerender({ eq: { ...eq, status: "EM_VERIFICACAO" }, selecionado: true });
    expect(screen.getByRole("row")).toHaveAttribute("aria-selected", "true");
    rerender({ selecionado: true, destaque: "alterado" });
    expect(screen.getByRole("row").className).toContain("bg-acc-soft");
    const antes = vi.mocked(acoes.renderAcoes).mock.calls.length;
    rerender({ selecionado: true, destaque: "alterado", versaoAcoes: "b" });
    expect(acoes.renderAcoes).toHaveBeenCalledTimes(antes + 1);
  });

  it("clique na linha abre os detalhes pelas ações recebidas", () => {
    const { acoes } = montar();
    fireEvent.click(screen.getByText("SN-5"));
    expect(acoes.cliqueDeSelecao).toHaveBeenCalledWith(expect.anything(), eq);
    expect(acoes.abrirDetalhes).toHaveBeenCalledWith(eq);
  });

  it.each([
    ["Ctrl", { ctrlKey: true }],
    ["Shift", { shiftKey: true }],
  ])("clique com %s no nome do cartão seleciona sem abrir os detalhes", (_modificador, modificador) => {
    const acoes: AcoesDaLinhaEquipamento = {
      abrirDetalhes: vi.fn(), alternarSelecao: vi.fn(), cliqueDeSelecao: vi.fn(() => true),
      cliqueNoCheckbox: vi.fn(), renderAcoes: vi.fn(() => null),
    };
    render(<ul><CartaoEquipamento eq={eq} selecionado={false} destaque={undefined} versaoAcoes="a" acoes={acoes} /></ul>);

    fireEvent.click(screen.getByRole("button", { name: "Abrir detalhes de HP M404" }), modificador);

    expect(acoes.cliqueDeSelecao).toHaveBeenCalledWith(expect.objectContaining(modificador), eq);
    expect(acoes.abrirDetalhes).not.toHaveBeenCalled();
  });

  it("clique simples no nome do cartão abre os detalhes", () => {
    const acoes: AcoesDaLinhaEquipamento = {
      abrirDetalhes: vi.fn(), alternarSelecao: vi.fn(), cliqueDeSelecao: vi.fn(() => false),
      cliqueNoCheckbox: vi.fn(), renderAcoes: vi.fn(() => null),
    };
    render(<ul><CartaoEquipamento eq={eq} selecionado={false} destaque={undefined} versaoAcoes="a" acoes={acoes} /></ul>);

    fireEvent.click(screen.getByRole("button", { name: "Abrir detalhes de HP M404" }));

    expect(acoes.cliqueDeSelecao).toHaveBeenCalledWith(expect.anything(), eq);
    expect(acoes.abrirDetalhes).toHaveBeenCalledWith(eq);
  });

  it.each([
    ["tabela", (props: LinhaEquipamentoProps) => <table><tbody><LinhaEquipamento {...props} /></tbody></table>],
    ["cartão", (props: LinhaEquipamentoProps) => <ul><CartaoEquipamento {...props} /></ul>],
  ])("Shift+clique no checkbox de %s mantém a seleção por intervalo", (_nome, elemento) => {
    const acoes: AcoesDaLinhaEquipamento = {
      abrirDetalhes: vi.fn(), alternarSelecao: vi.fn(), cliqueDeSelecao: vi.fn(() => false),
      cliqueNoCheckbox: vi.fn((event) => event.preventDefault()), renderAcoes: vi.fn(() => null),
    };
    const props: LinhaEquipamentoProps = { eq, selecionado: true, destaque: undefined, versaoAcoes: "a", acoes };
    render(elemento(props));
    fireEvent.click(screen.getByRole("checkbox"), { shiftKey: true });
    expect(acoes.cliqueNoCheckbox).toHaveBeenCalled();
    expect(acoes.alternarSelecao).not.toHaveBeenCalled();
  });
});
