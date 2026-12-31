import { afterEach, describe, expect, it } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { fundosDeModalAbertos, limparFundosDeModal, registrarFundoDeModal } from "./camadas-modais";

function Modal({ titulo, aberto }: { titulo: string; aberto: boolean }) {
  return (
    <Dialog open={aberto}>
      <DialogContent>
        <DialogTitle>{titulo}</DialogTitle>
        <DialogDescription>{titulo}</DialogDescription>
      </DialogContent>
    </Dialog>
  );
}

function fundos() {
  return Array.from(document.querySelectorAll<HTMLElement>("[data-state=open].fixed.inset-0"));
}

describe("camadas de modal", () => {
  afterEach(() => limparFundosDeModal());

  it("registrar e remover mexe na pilha", () => {
    const a = registrarFundoDeModal();
    const b = registrarFundoDeModal();
    expect(fundosDeModalAbertos()).toBe(2);
    a.remover();
    b.remover();
    expect(fundosDeModalAbertos()).toBe(0);
  });

  it("modal por cima de outro não escurece o fundo de novo; ao fechar o de baixo, o de cima escurece", () => {
    const { rerender } = render(<><Modal titulo="Primeiro" aberto /><Modal titulo="Segundo" aberto={false} /></>);
    expect(fundos()).toHaveLength(1);
    expect(fundos()[0]).not.toHaveAttribute("data-empilhado");

    rerender(<><Modal titulo="Primeiro" aberto /><Modal titulo="Segundo" aberto /></>);
    const [baixo, cima] = fundos();
    expect(baixo).not.toHaveAttribute("data-empilhado");
    expect(cima).toHaveAttribute("data-empilhado", "true");
    expect(cima).toHaveClass("bg-transparent");

    rerender(<><Modal titulo="Primeiro" aberto={false} /><Modal titulo="Segundo" aberto /></>);
    expect(fundos()).toHaveLength(1);
    expect(fundos()[0]).not.toHaveAttribute("data-empilhado");
  });

  it("dica aberta antes de um modal some quando o modal abre por cima", () => {
    const { rerender } = render(
      <TooltipProvider>
        <Tooltip open>
          <TooltipTrigger>Marcar Pronto</TooltipTrigger>
          <TooltipContent>Só muda a etapa</TooltipContent>
        </Tooltip>
        <Modal titulo="Confirmar" aberto={false} />
      </TooltipProvider>,
    );
    const dica = () => screen.getAllByText("Só muda a etapa")[0].closest("[data-side], [data-state]") as HTMLElement;
    expect(dica()).not.toHaveAttribute("hidden");

    act(() => {
      rerender(
        <TooltipProvider>
          <Tooltip open>
            <TooltipTrigger>Marcar Pronto</TooltipTrigger>
            <TooltipContent>Só muda a etapa</TooltipContent>
          </Tooltip>
          <Modal titulo="Confirmar" aberto />
        </TooltipProvider>,
      );
    });
    expect(dica()).toHaveAttribute("hidden");
  });

  function ModalComDica({ aberto, dicaAberta }: { aberto: boolean; dicaAberta: boolean }) {
    return (
      <Dialog open={aberto}>
        <DialogContent>
          <DialogTitle>Novo cliente</DialogTitle>
          <DialogDescription>Novo cliente</DialogDescription>
          <TooltipProvider>
            <Tooltip open={dicaAberta}>
              <TooltipTrigger>Buscar</TooltipTrigger>
              <TooltipContent>Buscar dados do CNPJ</TooltipContent>
            </Tooltip>
          </TooltipProvider>
        </DialogContent>
      </Dialog>
    );
  }
  const dicaDoModal = () =>
    screen.getAllByText("Buscar dados do CNPJ")[0].closest("[data-side], [data-state]") as HTMLElement;

  it("dica do próprio modal aparece quando aberta depois que o modal abriu", () => {
    const { rerender } = render(<ModalComDica aberto={false} dicaAberta={false} />);
    rerender(<ModalComDica aberto dicaAberta={false} />);
    expect(fundosDeModalAbertos()).toBe(1);
    act(() => {
      rerender(<ModalComDica aberto dicaAberta />);
    });
    expect(dicaDoModal()).not.toHaveAttribute("hidden");
  });

  it("dica do próprio modal aberta junto com ele não fica escondida", () => {
    render(<ModalComDica aberto dicaAberta />);
    expect(dicaDoModal()).not.toHaveAttribute("hidden");
  });

  it("dica de um modal some quando outro modal abre por cima dele", () => {
    const { rerender } = render(<><ModalComDica aberto dicaAberta /><Modal titulo="Confirmar" aberto={false} /></>);
    expect(dicaDoModal()).not.toHaveAttribute("hidden");
    act(() => {
      rerender(<><ModalComDica aberto dicaAberta /><Modal titulo="Confirmar" aberto /></>);
    });
    expect(dicaDoModal()).toHaveAttribute("hidden");
  });
});
