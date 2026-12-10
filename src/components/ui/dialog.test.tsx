import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Card, CardContent, CardHeader } from "@/components/ui/card";

function classesDoConteudo(className?: string) {
  render(
    <Dialog open>
      <DialogContent className={className} data-testid="conteudo">
        <DialogHeader>
          <DialogTitle>Título</DialogTitle>
          <DialogDescription>Descrição</DialogDescription>
        </DialogHeader>
        <DialogBody>Corpo</DialogBody>
        <DialogFooter>Rodapé</DialogFooter>
      </DialogContent>
    </Dialog>,
  );
  return screen.getByTestId("conteudo").className.split(/\s+/);
}

describe("DialogContent e a régua de espaço", () => {
  it("p-0 e gap-0 da tela substituem o padding e o gap do token (busca global)", () => {
    const classes = classesDoConteudo("gap-0 overflow-hidden p-0");
    expect(classes).toContain("p-0");
    expect(classes).toContain("gap-0");
    expect(classes).not.toContain("p-borda");
    expect(classes).not.toContain("gap-grupo");
  });

  it("a sangria das faixas usa o mesmo token do padding (sem transbordar em tela baixa)", () => {
    const classes = classesDoConteudo();
    expect(classes).toContain("p-borda");
    const faixas = classes.filter((c) => c.includes("data-slot=dialog-"));
    const sangrias = faixas.filter((c) => /:-m[xtb]-/.test(c));
    expect(sangrias.length).toBeGreaterThan(0);
    for (const c of sangrias) expect(c).toMatch(/:-m[xtb]-borda$/);
    for (const c of faixas.filter((c) => /:px-/.test(c))) expect(c).toMatch(/:px-borda$/);
  });
});

describe("Card e a régua de espaço", () => {
  it("o padding e o espaçamento pedidos pela tela vencem o token", () => {
    render(
      <Card>
        <CardHeader data-testid="cabecalho" className="flex-row items-center justify-between space-y-0" />
        <CardContent data-testid="zero" className="p-0" />
        <CardContent data-testid="cinco" className="p-5" />
      </Card>,
    );
    const cabecalho = screen.getByTestId("cabecalho").className.split(/\s+/);
    expect(cabecalho).toContain("space-y-0");
    expect(cabecalho).not.toContain("space-y-junto");
    expect(screen.getByTestId("zero").className.split(/\s+/)).not.toContain("p-borda");
    expect(screen.getByTestId("cinco").className.split(/\s+/)).not.toContain("p-borda");
  });
});
