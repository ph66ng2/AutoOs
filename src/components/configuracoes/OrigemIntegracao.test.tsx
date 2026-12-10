import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { OrigemIntegracao, textoAtualizacao } from "@/components/configuracoes/OrigemIntegracao";
import type { DetalhesOrigem } from "@/types";

function detalhes(parcial: Partial<DetalhesOrigem> = {}): DetalhesOrigem {
  return {
    origem: "empresa",
    empresa_configurada: true,
    empresa_disponivel: true,
    empresa_indisponivel_motivo: null,
    empresa_atualizado_em: "2026-12-01T13:00:00Z",
    empresa_atualizado_por: "Paulo",
    neste_computador: true,
    chave_disponivel: true,
    ...parcial,
  };
}

describe("OrigemIntegracao", () => {
  it("mostra a origem em uso e quem atualizou a configuração da empresa", () => {
    render(<OrigemIntegracao nome="SMTP" detalhes={detalhes()} onPromover={vi.fn()} />);
    expect(screen.getByTestId("origem-em-uso")).toHaveTextContent("Configuração da empresa");
    expect(screen.getByText(/Atualizada por Paulo em/)).toBeInTheDocument();
  });

  it.each([
    ["computador", "Este computador"],
    [null, "Nenhuma"],
  ] as const)("origem %s vira o rótulo %s", (origem, rotulo) => {
    render(<OrigemIntegracao nome="SMTP" detalhes={detalhes({ origem })} onPromover={vi.fn()} />);
    expect(screen.getByTestId("origem-em-uso")).toHaveTextContent(rotulo);
  });

  it("promover pede confirmação antes de gravar para a empresa", async () => {
    const user = userEvent.setup();
    const onPromover = vi.fn();
    render(<OrigemIntegracao nome="SMTP" detalhes={detalhes()} onPromover={onPromover} />);
    await user.click(screen.getByRole("button", { name: "Usar a configuração deste computador para toda a empresa" }));
    expect(onPromover).not.toHaveBeenCalled();
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("A configuração da empresa será substituída");
    await user.click(screen.getByRole("button", { name: "Usar para toda a empresa" }));
    expect(onPromover).toHaveBeenCalledTimes(1);
  });

  it("não oferece preferir o cofre local à configuração da empresa", () => {
    render(<OrigemIntegracao nome="SMTP" detalhes={detalhes()} onPromover={vi.fn()} />);
    expect(screen.queryByRole("switch")).not.toBeInTheDocument();
    expect(screen.queryByText(/nesta máquina/)).not.toBeInTheDocument();
  });

  it("explica quando o cofre local vale por falta da configuração da empresa", () => {
    render(<OrigemIntegracao nome="SMTP" detalhes={detalhes({ origem: "computador", empresa_configurada: false, empresa_disponivel: false })} onPromover={vi.fn()} />);
    expect(screen.getByText("Enquanto a empresa não tiver uma configuração utilizável aqui, vale a deste computador.")).toBeInTheDocument();
  });

  it("sem chave neste computador: avisa e não oferece promover", () => {
    render(
      <OrigemIntegracao
        nome="SMTP"
        detalhes={detalhes({ origem: "computador", empresa_disponivel: false, chave_disponivel: false, empresa_indisponivel_motivo: "este computador não tem a chave" })}
        onPromover={vi.fn()}
       
      />,
    );
    expect(screen.getByRole("status")).toHaveTextContent("A configuração da empresa está indisponível neste computador: este computador não tem a chave.");
    expect(screen.queryByRole("button", { name: /para toda a empresa/ })).not.toBeInTheDocument();
  });

  it("configuração da empresa ilegível por chave diferente não oferece promover", () => {
    render(<OrigemIntegracao nome="SMTP" detalhes={detalhes({
      origem: "computador",
      empresa_configurada: true,
      empresa_disponivel: false,
      chave_disponivel: true,
      neste_computador: true,
      empresa_indisponivel_motivo: "o segredo não confere",
    })} onPromover={vi.fn()} />);
    expect(screen.getByRole("status")).toHaveTextContent("indisponível neste computador");
    expect(screen.queryByRole("button", { name: /Usar a configuração deste computador/ })).not.toBeInTheDocument();
  });

  it("sem configuração no cofre deste computador: não oferece promover", () => {
    render(<OrigemIntegracao nome="SMTP" detalhes={detalhes({ neste_computador: false })} onPromover={vi.fn()} />);
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("texto de atualização só com o que existe", () => {
    expect(textoAtualizacao(detalhes({ empresa_atualizado_em: null }))).toBe("Atualizada por Paulo");
    expect(textoAtualizacao(detalhes({ empresa_atualizado_em: null, empresa_atualizado_por: null }))).toBeNull();
  });
});
