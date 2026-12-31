import { describe, expect, it } from "vitest";
import * as edge from "../../supabase/functions/_shared/documento.ts";
import {
  cnpjValido,
  cpfValido,
  formatarDocumentoCompleto,
  mascararCnpj,
  mascararDocumento,
  normalizarDocumento,
  tipoDocumento,
} from "./documento";
import { clienteSchema, detectarTipoDocumento, formatarDocumento, validarCNPJ, validarCPF } from "./validations";
import { formatarCnpj } from "./portaria";

const BB = "00000000E08G12";

describe("CNPJ alfanumérico", () => {
  it.each([BB, "12ABC34501DE35", "00000000000191", "11222333000181"])("%s é válido", (cnpj) => {
    expect(cnpjValido(cnpj)).toBe(true);
    expect(validarCNPJ(formatarDocumentoCompleto(cnpj)!.toLowerCase())).toBe(true);
  });

  it.each(["00000000E08G13", "00000000E08G22", "12ABC34501DE36", "00000000000192", "00000000000000", "00000000E08G1A", "00000000E08G1", ""])(
    "%s é recusado",
    (cnpj) => {
      expect(cnpjValido(cnpj)).toBe(false);
      expect(validarCNPJ(cnpj)).toBe(false);
    },
  );

  it("CPF continua só com números", () => {
    expect(cpfValido("52998224725")).toBe(true);
    expect(validarCPF("529.982.247-25")).toBe(true);
    expect(validarCPF("5299822472A")).toBe(false);
    expect(tipoDocumento("5299822472A")).toBeNull();
  });

  it.each(["00.000.000/E08G-12", " 00.000.000/e08g-12 ", "CNPJ: 00000000 e08g 12", BB])("normaliza %s", (entrada) => {
    expect(normalizarDocumento(entrada)).toBe(BB);
    expect(detectarTipoDocumento(entrada)).toBe("CNPJ");
  });

  it("a máscara acompanha a digitação caractere a caractere", () => {
    const digitar = (texto: string) => [...texto].reduce((campo, c) => formatarDocumento(campo + c), "");
    expect(digitar("00000000e08g12")).toBe("00.000.000/E08G-12");
    expect(digitar("12abc34501de35")).toBe("12.ABC.345/01DE-35");
    expect(digitar("11222333000181")).toBe("11.222.333/0001-81");
    expect(digitar("52998224725")).toBe("529.982.247-25");
    expect(digitar("cnpj12340001")).toBe("CN.PJ1.234/0001");
    // Os dígitos verificadores são sempre números e nada passa de 14 posições.
    expect(digitar("00000000e08gx1y29")).toBe("00.000.000/E08G-12");
    expect(mascararDocumento("")).toBe("");
  });

  it("letra no fim de um CPF mantém a máscara de CPF e fica à mostra", () => {
    expect(mascararDocumento("529.982.247-2a")).toBe("529.982.247-2A");
    expect(mascararDocumento("529.982.247-a")).toBe("529.982.247-A");
    expect(validarCPF("529.982.247-2A")).toBe(false);
    // Nas 9 primeiras posições, ou a partir da 12ª, só pode ser CNPJ.
    expect(mascararDocumento("00000000e")).toBe("00.000.000/E");
    expect(mascararDocumento("529.982.247-25a")).toBe("52.998.224/725A");
    const digitar = (texto: string) => [...texto].reduce((campo, c) => mascararDocumento(campo + c), "");
    expect(digitar("00000000000a12")).toBe("00.000.000/000A-12");
    expect(digitar("0000000000ab12")).toBe("00.000.000/00AB-12");
  });

  it("o campo só de CNPJ nunca usa a máscara de CPF", () => {
    const digitar = (texto: string) => [...texto].reduce((campo, c) => mascararCnpj(campo + c), "");
    expect(digitar("12abc34501de35")).toBe("12.ABC.345/01DE-35");
    expect(digitar("52998224725")).toBe("52.998.224/725");
    expect(mascararCnpj("cnpj: 00.000.000/e08g-12")).toBe("00.000.000/E08G-12");
    expect(mascararCnpj("")).toBe("");
  });

  it.each(["529982247A25", "52998224725A", "529982247A2B5C", "00000000E08G1A"])("%s guarda as letras e é inválido", (valor) => {
    expect(normalizarDocumento(valor)).toBe(valor);
    expect(edge.normalizarDocumento(valor)).toBe(valor);
    expect(tipoDocumento(valor)).toBeNull();
    expect(edge.tipoDocumento(valor)).toBeNull();
  });

  it("CNPJ com 11 números e 3 letras não é confundido com CPF", () => {
    expect(tipoDocumento("1A2B3C45678901")).toBe("CNPJ");
    expect(formatarCnpj("1A2B3C45678901")).toBe("1A.2B3.C45/6789-01");
  });

  it("o cadastro aceita e trata como empresa", () => {
    const base = { documento: "00.000.000/E08G-12", tipo_pessoa: "PJ", email: "" };
    expect(clienteSchema.safeParse({ ...base, razao_social: "Banco do Brasil" }).success).toBe(true);
    expect(clienteSchema.safeParse(base).error?.issues[0]?.path).toEqual(["razao_social"]);
    expect(clienteSchema.safeParse({ ...base, documento: "00.000.000/E08G-13", razao_social: "X SA" }).success).toBe(false);
  });

  it("as Edge Functions normalizam do mesmo jeito", () => {
    for (const valor of ["00.000.000/e08g-12", "CNPJ: 11.222.333/0001-81", "CPF 529.982.247-25", "cnpj12340001", "1A2B3C45678901", "abc", ""]) {
      expect(edge.normalizarDocumento(valor)).toBe(normalizarDocumento(valor));
      expect(edge.tipoDocumento(valor)).toBe(tipoDocumento(valor));
    }
    expect(edge.normalizarDocumento(null)).toBe("");
  });
});
