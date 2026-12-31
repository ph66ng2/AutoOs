/**
 * ╔══════════════════════════════════════════════════════════════╗
 * ║  lib/validations.ts — Validações, Schemas e Formatadores    ║
 * ╠══════════════════════════════════════════════════════════════╣
 * ║  Contém toda a lógica de validação e formatação do sistema: ║
 * ║  - Validação matemática de CPF e CNPJ                       ║
 * ║  - Detecção automática PF/PJ pelo tamanho do documento      ║
 * ║  - Máscaras de formatação (CPF, CNPJ, telefone, CEP)        ║
 * ║  - Schemas Zod para validação de formulários                 ║
 * ║                                                              ║
 * ║  DEPENDE DE: zod                                             ║
 * ║                                                              ║
 * ║  USADO POR:                                                  ║
 * ║  - pages/Equipamentos.tsx (equipamentoSchema)                ║
 * ║  - pages/Clientes.tsx (clienteSchema + formatadores)        ║
 * ║  - components/ClienteSelector.tsx (clienteSchema + format.) ║
 * ║  - pages/Insumos.tsx (produtoSchema, movimentacaoSchema)    ║
 * ╚══════════════════════════════════════════════════════════════╝
 */

import { z } from "zod";
import {
  cnpjValido,
  cpfValido,
  documentoValido,
  mascararDocumento,
  normalizarDocumento,
  tipoDocumento,
} from "@/lib/documento";
import { erroDaChave } from "@/lib/notas-fiscais";

// ─── CPF e CNPJ ─────────────────────────────────────────
// As regras (numérico e alfanumérico) ficam em `lib/documento.ts`.
/** Valida CPF (com ou sem máscara) pelos dois dígitos verificadores. */
export function validarCPF(cpf: string): boolean {
  return cpfValido(normalizarDocumento(cpf));
}

/** Valida CNPJ numérico ou alfanumérico (com ou sem máscara) pelos dois dígitos verificadores. */
export function validarCNPJ(cnpj: string): boolean {
  return cnpjValido(normalizarDocumento(cnpj));
}

/**
 * Detecta se o documento é CPF (11 dígitos) ou CNPJ (14 posições, com ou sem letras).
 * Conecta-se a: ClienteSelector.tsx e Clientes.tsx (detecção em tempo real)
 */
export function detectarTipoDocumento(documento: string): "CPF" | "CNPJ" | null {
  return tipoDocumento(documento);
}

/**
 * Máscara de CPF (000.000.000-00) ou CNPJ (00.000.000/0001-00, 00.000.000/E08G-12) durante a digitação.
 * Conecta-se a: ClienteSelector.tsx, Clientes.tsx (nos inputs de documento)
 */
export function formatarDocumento(valor: string): string {
  return mascararDocumento(valor);
}

/**
 * Formata telefone: (00) 0000-0000 ou (00) 00000-0000 (celular).
 * Conecta-se a: ClienteSelector.tsx, Clientes.tsx, HistoricoComunicacoes
 */
export function formatarTelefone(valor: string): string {
  const numeros = digitosTelefoneBr(valor).substring(0, 11);
  if (numeros.length <= 10) {
    return numeros
      .replace(/(\d{2})(\d)/, "($1) $2")
      .replace(/(\d{4})(\d{1,4})$/, "$1-$2");
  }
  return numeros
    .replace(/(\d{2})(\d)/, "($1) $2")
    .replace(/(\d{5})(\d{1,4})$/, "$1-$2");
}

/** Formata CEP: 00000-000. Conecta-se a: ClienteSelector.tsx, Clientes.tsx */
export function formatarCEP(valor: string): string {
  const numeros = valor.replace(/\D/g, "").substring(0, 8);
  return numeros.replace(/(\d{5})(\d{1,3})$/, "$1-$2");
}

// ─── Schemas ────────────────────────────────────────────
/**
 * Schema Zod para formulário de equipamento (campos básicos).
 * O restante dos dados (cliente, datas, etc) é adicionado no onSubmit.
 * Conecta-se a: Equipamentos.tsx (useForm com zodResolver)
 */export const equipamentoSchema = z.object({
  serial_number: z
    .string()
    .min(3, "Número de série deve ter no mínimo 3 caracteres")
    .max(50, "Número de série muito longo"),
  patrimonio: z.string().max(80, "Patrimônio muito longo").optional().or(z.literal("")),
  marca: z.string().min(2, "Marca é obrigatória"),
  modelo: z.string().min(2, "Modelo é obrigatório"),
  tipo: z.string().min(1, "Selecione um tipo"),
  status: z.string().default("RECEBIDO"),
  defeito_relatado: z.string().min(3, "Defeito é obrigatório"),
   acessorios: z.array(z.string()).optional(),
   acessorios_outros: z.string().optional().or(z.literal("")),
   observacoes: z.string().max(1000).optional().or(z.literal("")),
});

export type EquipamentoFormData = z.infer<typeof equipamentoSchema>;

/**
 * Remove máscara e, se houver DDI 55 (12 ou 13 dígitos), deixa só o número nacional.
 * DDD 55 (Santa Maria) com 11 dígitos não é cortado.
 */
export function digitosTelefoneBr(valor: string): string {
  let digitos = valor.replace(/\D/g, "");
  if ((digitos.length === 12 || digitos.length === 13) && digitos.startsWith("55")) {
    digitos = digitos.slice(2);
  }
  return digitos;
}

/**
 * Celular brasileiro com DDD: 11 dígitos após remover não-dígitos, DDD entre 11 e 99
 * e o 9 logo após o DDD. Aceita prefixo +55. Fixo (10 dígitos) é recusado.
 * Conecta-se a: clienteSchema (contato inicial de PJ), QuemRecebeOrcamentoDialog, ContatoResponsavelSelector
 */
export function celularValido(valor: string): boolean {
  const digitos = digitosTelefoneBr(valor);
  if (digitos.length !== 11) return false;
  const ddd = Number(digitos.slice(0, 2));
  return ddd >= 11 && ddd <= 99 && digitos[2] === "9";
}

/**
 * Schema Zod para formulário de cliente (PF e PJ).
 * Usa superRefine para validar condicionalmente:
 * - PF (≤11 díg): nome obrigatório
 * - PJ (CNPJ de 14 posições): razao_social obrigatória
 * Campo telefone é opcional.
 * Conecta-se a: Clientes.tsx, ClienteSelector.tsx (useForm com zodResolver)
 */
export const clienteSchema = z.object({
   // Documento (obrigatório)
   documento: z
     .string()
     .min(1, "CPF ou CNPJ é obrigatório")
     .refine(
       (val) => tipoDocumento(val) !== null,
       {
         message:
           "Complete o número: CPF deve ter 11 dígitos e CNPJ 14 posições, com ou sem letras (confira se nada ficou faltando).",
       }
     )
     .refine(
       (val) => documentoValido(normalizarDocumento(val)),
       {
         message:
           "CPF ou CNPJ não confere nos dígitos verificadores. Verifique cada caractere ou use um documento oficialmente válido.",
       }
     ),
   tipo_pessoa: z.enum(["PF", "PJ"]).default("PF"),

   // PF
   nome: z.string().optional().or(z.literal("")),

   // PJ
   razao_social: z.string().optional().or(z.literal("")),
   nome_fantasia: z.string().optional().or(z.literal("")),
   inscricao_estadual: z.string().optional().or(z.literal("")),

   // Contato
   telefone: z.string().optional().or(z.literal("")),
   telefone_secundario: z.string().optional().or(z.literal("")),
   email: z
     .union([z.literal(""), z.string().email("E-mail inválido")]),

   // Endereço
   cep: z.string().optional().or(z.literal("")),
   endereco: z.string().optional().or(z.literal("")),
   numero: z.string().optional().or(z.literal("")),
   complemento: z.string().optional().or(z.literal("")),
   bairro: z.string().optional().or(z.literal("")),
   cidade: z.string().optional().or(z.literal("")),
uf: z.string().max(2).optional().or(z.literal("")),

    // Preferências
   observacoes: z.string().optional().or(z.literal("")),
   // Portal do Cliente: exige o número da OC para aceitar orçamentos
   exige_ordem_compra: z.boolean().optional(),
   // Contato inicial obrigatório para PJ (validado no superRefine)
   exigir_contato_inicial: z.boolean().optional(),
   contato_nome: z.string().optional(),
   contato_telefone: z.string().optional(),
   contato_email: z.string().optional(),
 }).superRefine((data, ctx) => {
   const tipo = tipoDocumento(data.documento);
   if (tipo === "CPF") {
     // PF: nome obrigatório
     if (!data.nome || data.nome.trim().length < 2) {
       ctx.addIssue({
         code: z.ZodIssueCode.custom,
         message: "Nome completo é obrigatório para Pessoa Física",
         path: ["nome"],
       });
     }
   } else if (tipo === "CNPJ") {
     // PJ: razao_social obrigatória
     if (!data.razao_social || data.razao_social.trim().length < 2) {
       ctx.addIssue({
         code: z.ZodIssueCode.custom,
         message: "Razão Social é obrigatória para Pessoa Jurídica",
         path: ["razao_social"],
       });
     }
   }

   // Contato inicial: só quando a flag está ligada e o cadastro é PJ
   if (data.tipo_pessoa === "PJ" && data.exigir_contato_inicial) {
     if (!data.contato_nome || data.contato_nome.trim().length < 2) {
       ctx.addIssue({
         code: z.ZodIssueCode.custom,
         message: "Informe o nome do contato.",
         path: ["contato_nome"],
       });
     }
     if (!celularValido(data.contato_telefone ?? "")) {
       ctx.addIssue({
         code: z.ZodIssueCode.custom,
         message: "Informe o celular com DDD e o 9 (11 dígitos).",
         path: ["contato_telefone"],
       });
     }
     if (data.contato_email && data.contato_email.trim() !== "") {
       if (!z.string().email().safeParse(data.contato_email.trim()).success) {
         ctx.addIssue({
           code: z.ZodIssueCode.custom,
           message: "E-mail do contato inválido.",
           path: ["contato_email"],
         });
       }
     }
   }

  });

export type ClienteFormData = z.infer<typeof clienteSchema>;

/**
 * Validação de contato operacional do cliente.
 * Nome é obrigatório; email e telefone só são validados quando preenchidos.
 */
export const clienteContatoSchema = z.object({
  nome: z.string().trim().min(1, "Nome é obrigatório").max(160, "Nome muito longo"),
  email: z.union([z.literal(""), z.string().email("E-mail inválido")]),
  telefone: z.string().refine(
    (value) => {
      if (!value.trim()) return true;
      const digits = digitosTelefoneBr(value);
      return digits.length === 10 || digits.length === 11;
    },
    "Telefone inválido",
  ),
});

/** Painel de contatos: contato novo de PJ sem outro celular, ou edição do último celular, exige 11 dígitos. */
export function schemaContatoCliente(exigeCelularPj: boolean) {
  return clienteContatoSchema.superRefine((data, ctx) => {
    if (!exigeCelularPj) return;
    if (!celularValido(data.telefone ?? "")) {
      ctx.addIssue({
        code: z.ZodIssueCode.custom,
        message: "Informe o celular com DDD e o 9 (11 dígitos).",
        path: ["telefone"],
      });
    }
  });
}

export type ClienteContatoFormData = z.infer<typeof clienteContatoSchema>;

/**
 * Schema Zod para formulário de produto (insumo de estoque).
 * Campos numéricos usam z.coerce para converter string → number.
 * Conecta-se a: Insumos.tsx (useForm com zodResolver)
 */
export const produtoSchema = z.object({
  codigo: z.string().min(1, "Código é obrigatório"),
  nome: z.string().min(2, "Nome é obrigatório"),
  descricao: z.string().optional().or(z.literal("")),
  categoria: z.string().min(1, "Selecione uma categoria"),
  quantidade_estoque: z.coerce.number().int().min(0).default(0),
  quantidade_minima: z.coerce.number().int().min(0).default(5),
  preco_custo: z.coerce.number().min(0).default(0),
  preco_venda: z.coerce.number().min(0).default(0),
  localizacao: z.string().optional().or(z.literal("")),
});

export type ProdutoFormData = z.infer<typeof produtoSchema>;

/** Schema Zod para cadastro de serviços padrão com preço pré-definido. */
export const servicoCatalogoSchema = z.object({
  nome: z.string().min(2, "Nome do serviço é obrigatório"),
  descricao: z.string().optional().or(z.literal("")),
  preco_padrao: z.coerce
    .number()
    .min(0, "Preço não pode ser negativo. Use 0,00 para garantia."),
});

export type ServicoCatalogoFormData = z.infer<typeof servicoCatalogoSchema>;

/**
 * Schema Zod para movimentação de estoque (entrada/saída).
 * Conecta-se a: Insumos.tsx (dialog de movimentação)
 */
export const movimentacaoSchema = z.object({
  tipo: z.enum(["ENTRADA", "SAIDA"]),
  quantidade: z.coerce.number().int().min(1, "Quantidade mínima é 1"),
  origem: z.string().min(1, "Informe a origem/motivo"),
  referencia: z.string().optional().or(z.literal("")),
});

export type MovimentacaoFormData = z.infer<typeof movimentacaoSchema>;

/**
 * Schema Zod da nota fiscal anexada (Notas fiscais). Mesmas regras do backend
 * (`validar_nota` em commands/notas_fiscais.rs): só o número é obrigatório.
 */
export const notaFiscalSchema = z.object({
  tipo_documento: z.enum(["NFE", "NFCE", "NFSE", "OUTRO"]),
  numero: z.string().trim().min(1, "Informe o número da nota.").max(20, "Até 20 caracteres."),
  serie: z.string().trim().max(5, "Até 5 caracteres.").optional().or(z.literal("")),
  // Conferida junto com o tipo (superRefine): NFS-e tem 50 posições; as outras, 44 dígitos.
  chave_acesso: z.string().optional().or(z.literal("")),
  valor_total: z.number().min(0, "O valor não pode ser negativo.").max(999_999_999_999.99).optional(),
  data_emissao: z.string().optional().or(z.literal("")),
  emitente_nome: z.string().trim().max(200, "Até 200 caracteres.").optional().or(z.literal("")),
  emitente_documento: z
    .string()
    .optional()
    .or(z.literal(""))
    .refine((valor) => {
      const documento = normalizarDocumento(valor);
      return documento.length === 0 || documentoValido(documento);
    }, "CNPJ ou CPF inválido: confira os dígitos verificadores (o CNPJ pode ter letras)."),
  observacao: z.string().trim().max(500, "Até 500 caracteres.").optional().or(z.literal("")),
}).superRefine((dados, ctx) => {
  const erro = erroDaChave(dados.tipo_documento, dados.chave_acesso ?? "");
  if (erro) ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["chave_acesso"], message: erro });
});

export type NotaFiscalFormData = z.infer<typeof notaFiscalSchema>;
