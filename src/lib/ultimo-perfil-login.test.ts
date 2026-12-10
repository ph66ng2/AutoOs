import { describe, expect, it } from "vitest";
import { selecionarUltimoPerfilLogin } from "@/lib/ultimo-perfil-login";

const perfis = [
  { id: 1, ativo: true },
  { id: 2, ativo: true },
  { id: 3, ativo: false },
];

describe("selecionarUltimoPerfilLogin", () => {
  it("prefere o id salvo se o perfil ainda estiver ativo", () => {
    expect(selecionarUltimoPerfilLogin(perfis, "2", 1)).toBe("2");
  });

  it.each(["99", "3", null])("usa o perfil ativo quando o id salvo é %s", (idSalvo) => {
    expect(selecionarUltimoPerfilLogin(perfis, idSalvo, 1)).toBe("1");
  });
});
