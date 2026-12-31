import { useEffect, useRef, useState, type DragEvent } from "react";
import { normalizarDocumento } from "@/lib/documento";
import { Controller, useForm } from "react-hook-form";
import { zodResolver } from "@hookform/resolvers/zod";
import { FileCode2, FileText, Info, Loader2, Upload, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { DateIsoInput } from "@/components/ui/date-iso-input";
import { ValorDecimalInput } from "@/components/ui/valor-decimal-input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ClienteDaNota, type ClienteEscolhido } from "@/components/notas-fiscais/ClienteDaNota";
import { useLeituraPdfNota, useLeituraXmlNota } from "@/hooks/useNotasFiscais";
import { cn } from "@/lib/utils";
import { notaFiscalSchema, type NotaFiscalFormData } from "@/lib/validations";
import {
  arquivoEmBase64,
  camposDoXml,
  formatarDocumentoNota,
  juntarArquivos,
  listarCampos,
  normalizarChave,
  soDigitos,
  tamanhoLegivel,
  tipoDoArquivo,
  TIPOS_DOCUMENTO,
} from "@/lib/notas-fiscais";
import type { EdicaoNotaFiscalInput, NotaFiscal, NovaNotaFiscalInput } from "@/types";

const VAZIO: NotaFiscalFormData = {
  tipo_documento: "NFE",
  numero: "",
  serie: "",
  chave_acesso: "",
  valor_total: undefined,
  data_emissao: "",
  emitente_nome: "",
  emitente_documento: "",
  observacao: "",
};

/** De onde vieram os campos preenchidos: o XML manda; o PDF só entra quando não há XML. */
type OrigemLeitura = "XML" | "PDF";

type LeituraArquivo =
  | { estado: "nenhum" }
  | { estado: "lendo"; origem: OrigemLeitura }
  | { estado: "lido"; origem: OrigemLeitura; avisos: string[] }
  | { estado: "falhou"; origem: OrigemLeitura; motivo: string };

type Resposta = { sucesso: true } | { sucesso: false; erro: string };

interface AnexarNotaDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Aba da OS: a nota já vem vinculada a esta OS (e o backend usa o cliente dela). */
  os?: { id: number; resumo: string };
  onAnexar?: (input: NovaNotaFiscalInput) => Promise<Resposta>;
  /** Com `nota`, o diálogo edita os dados dela (sem arquivos; eles mudam por "Acrescentar/Trocar"). */
  nota?: NotaFiscal | null;
  onEditar?: (input: EdicaoNotaFiscalInput) => Promise<Resposta>;
}

function valoresDaNota(nota: NotaFiscal): NotaFiscalFormData {
  return {
    tipo_documento: nota.tipo_documento,
    numero: nota.numero ?? "",
    serie: nota.serie ?? "",
    chave_acesso: nota.chave_acesso ?? "",
    valor_total: nota.valor_total ?? undefined,
    data_emissao: nota.data_emissao ?? "",
    emitente_nome: nota.emitente_nome ?? "",
    emitente_documento: formatarDocumentoNota(nota.emitente_documento ?? ""),
    observacao: nota.observacao ?? "",
  };
}

export function AnexarNotaDialog({ open, onOpenChange, os, onAnexar, nota, onEditar }: AnexarNotaDialogProps) {
  const editando = Boolean(nota);
  const [arquivos, setArquivos] = useState<File[]>([]);
  const [recusados, setRecusados] = useState<string[]>([]);
  const [arrastando, setArrastando] = useState(false);
  const [leitura, setLeitura] = useState<LeituraArquivo>({ estado: "nenhum" });
  const [osNumero, setOsNumero] = useState("");
  const [cliente, setCliente] = useState<ClienteEscolhido | null>(null);
  const [salvando, setSalvando] = useState(false);
  const [erro, setErro] = useState<string | null>(null);
  const seletorRef = useRef<HTMLInputElement>(null);
  // Arquivo (XML ou, sem XML, PDF) cujos campos estão aplicados no formulário.
  const arquivoLido = useRef<File | null>(null);
  const camposAplicados = useRef<Partial<Record<keyof NotaFiscalFormData, unknown>>>({});
  const lerXmlNota = useLeituraXmlNota();
  const lerPdfNota = useLeituraPdfNota();

  const form = useForm<NotaFiscalFormData>({ resolver: zodResolver(notaFiscalSchema), defaultValues: VAZIO });
  const { register, control, handleSubmit, formState: { errors }, reset, setValue } = form;

  useEffect(() => {
    if (!open) return;
    reset(nota ? valoresDaNota(nota) : VAZIO);
    setArquivos([]);
    setRecusados([]);
    setLeitura({ estado: "nenhum" });
    setOsNumero(nota?.equipamento_id ? String(nota.equipamento_id) : "");
    setCliente(nota?.cliente_id ? { id: nota.cliente_id, nome: nota.cliente_nome ?? `Cliente #${nota.cliente_id}` } : null);
    setErro(null);
    arquivoLido.current = null;
    camposAplicados.current = {};
    // A nota aberta é lida só ao abrir: recarga ao vivo não apaga o que está sendo digitado.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, reset]);

  /** Limpa os campos ainda iguais aos aplicados pela leitura anterior; devolve os editados à mão. */
  function desfazerLeitura(): Set<keyof NotaFiscalFormData> {
    const editadosManualmente = new Set<keyof NotaFiscalFormData>();
    for (const [campo, valorLido] of Object.entries(camposAplicados.current) as [keyof NotaFiscalFormData, unknown][]) {
      if (Object.is(form.getValues(campo), valorLido)) {
        setValue(campo, VAZIO[campo] as never, { shouldValidate: true, shouldDirty: true });
      } else editadosManualmente.add(campo);
    }
    camposAplicados.current = {};
    return editadosManualmente;
  }

  /** `jaEditados`: campos editados à mão já apurados por quem desfez a leitura anterior (remover). */
  async function lerArquivo(arquivo: File, origem: OrigemLeitura, jaEditados?: Set<keyof NotaFiscalFormData>) {
    // Edições manuais ficam; o resto do que a leitura anterior preencheu dá lugar à nova.
    const editadosManualmente = new Set([...(jaEditados ?? []), ...desfazerLeitura()]);
    arquivoLido.current = arquivo;
    setLeitura({ estado: "lendo", origem });
    try {
      const base64 = await arquivoEmBase64(arquivo);
      const dados = await (origem === "XML" ? lerXmlNota(base64) : lerPdfNota(base64));
      if (arquivoLido.current !== arquivo) return;
      const campos = camposDoXml(dados);
      if (campos.emitente_documento) campos.emitente_documento = formatarDocumentoNota(campos.emitente_documento);
      for (const [campo, valor] of Object.entries(campos)) {
        const chave = campo as keyof NotaFiscalFormData;
        if (editadosManualmente.has(chave)) continue;
        camposAplicados.current[chave] = valor;
        setValue(chave, valor as never, { shouldValidate: true, shouldDirty: true });
      }
      setLeitura({ estado: "lido", origem, avisos: dados.avisos });
    } catch (err) {
      if (arquivoLido.current !== arquivo) return;
      setLeitura({ estado: "falhou", origem, motivo: typeof err === "string" ? err : `Não foi possível ler o ${origem}.` });
    }
  }

  /** O XML manda; sem ele, o PDF preenche o que der. */
  function lerOQueDer(lista: File[], jaEditados?: Set<keyof NotaFiscalFormData>) {
    const xml = lista.find((arquivo) => tipoDoArquivo(arquivo.name) === "XML");
    const pdf = lista.find((arquivo) => tipoDoArquivo(arquivo.name) === "PDF");
    if (xml) {
      if (xml !== arquivoLido.current) void lerArquivo(xml, "XML", jaEditados);
    } else if (pdf) {
      if (pdf !== arquivoLido.current) void lerArquivo(pdf, "PDF", jaEditados);
    }
  }

  function adicionar(lista: FileList | File[]) {
    const { arquivos: juntos, recusados: fora } = juntarArquivos(arquivos, Array.from(lista));
    setArquivos(juntos);
    setRecusados(fora);
    lerOQueDer(juntos);
  }

  function remover(arquivo: File) {
    const restantes = arquivos.filter((item) => item !== arquivo);
    setArquivos(restantes);
    if (arquivo === arquivoLido.current) {
      arquivoLido.current = null;
      const editados = desfazerLeitura();
      setLeitura({ estado: "nenhum" });
      // Saiu o XML e ficou o PDF: o PDF preenche o que der, sem passar por cima do editado à mão.
      lerOQueDer(restantes, editados);
    }
  }

  function soltar(evento: DragEvent<HTMLElement>) {
    evento.preventDefault();
    setArrastando(false);
    if (evento.dataTransfer.files.length > 0) adicionar(evento.dataTransfer.files);
  }

  async function salvar(dados: NotaFiscalFormData) {
    if (!editando && arquivos.length === 0) {
      setErro("Anexe o PDF ou o XML da nota.");
      return;
    }
    const numeroOs = os && !editando ? os.id : osNumero.trim() ? Number(soDigitos(osNumero)) : null;
    const campos = {
      equipamento_id: numeroOs || null,
      cliente_id: cliente?.id ?? null,
      tipo_documento: dados.tipo_documento,
      numero: dados.numero.trim(),
      serie: dados.serie?.trim() || null,
      chave_acesso: dados.chave_acesso ? normalizarChave(dados.tipo_documento, dados.chave_acesso) || null : null,
      valor_total: dados.valor_total ?? null,
      data_emissao: dados.data_emissao || null,
      emitente_nome: dados.emitente_nome?.trim() || null,
      emitente_documento: normalizarDocumento(dados.emitente_documento) || null,
      observacao: dados.observacao?.trim() || null,
    };
    setSalvando(true);
    setErro(null);
    try {
      let resultado: Resposta;
      if (nota && onEditar) {
        resultado = await onEditar({ ...campos, id: nota.id, versao: nota.atualizado_em });
      } else if (onAnexar) {
        resultado = await onAnexar({
          ...campos,
          arquivos: await Promise.all(
            arquivos.map(async (arquivo) => ({ nome: arquivo.name, conteudo_base64: await arquivoEmBase64(arquivo) })),
          ),
        });
      } else return;
      if (resultado.sucesso) onOpenChange(false);
      else setErro(resultado.erro);
    } catch (err) {
      setErro(err instanceof Error ? err.message : editando ? "Não foi possível salvar a nota." : "Não foi possível anexar a nota.");
    } finally {
      setSalvando(false);
    }
  }

  const veioDoXml = nota?.arquivos.some((arquivo) => arquivo.tipo === "XML") ? (nota.campos_do_xml ?? []) : [];

  return (
    <Dialog open={open} onOpenChange={(aberto) => !salvando && onOpenChange(aberto)}>
      <DialogContent tamanho="g" aria-describedby={undefined}>
        <DialogHeader>
          <DialogTitle>{editando ? "Editar nota fiscal" : "Anexar nota fiscal"}</DialogTitle>
        </DialogHeader>
        <form onSubmit={handleSubmit(salvar)} className="flex min-h-0 flex-1 flex-col" noValidate>
          <DialogBody className="space-y-grupo">
            {editando && veioDoXml.length > 0 && (
              <p className="flex items-start gap-2 text-sm text-muted-foreground">
                <Info className="mt-1 h-4 w-4 shrink-0" aria-hidden="true" />
                <span>
                  Vieram do XML: {listarCampos(veioDoXml)}. Se você trocar o XML, só esses mudam; o que você editar aqui fica.
                </span>
              </p>
            )}
            {!editando && (
            <div
              onDragOver={(evento) => { evento.preventDefault(); setArrastando(true); }}
              onDragLeave={() => setArrastando(false)}
              onDrop={soltar}
              className={cn(
                "rounded-xl border border-dashed p-4 transition-colors duration-rapida",
                arrastando ? "border-primary bg-acc-soft" : "border-input",
              )}
            >
              <input
                ref={seletorRef}
                type="file"
                multiple
                accept=".pdf,.xml,application/pdf,application/xml,text/xml"
                className="sr-only"
                aria-label="Escolher arquivos da nota"
                onChange={(evento) => {
                  if (evento.target.files) adicionar(evento.target.files);
                  evento.target.value = "";
                }}
              />
              <button
                type="button"
                onClick={() => seletorRef.current?.click()}
                className="flex w-full flex-col items-center gap-2 rounded-lg py-3 text-center focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                <Upload className="h-5 w-5 text-muted-foreground" aria-hidden="true" />
                <span className="text-sm font-semibold">Arraste o PDF e o XML ou clique para escolher</span>
                <span className="text-xs text-muted-foreground">Até 10 MB cada. O XML preenche os campos; sem XML, o PDF preenche o que der.</span>
              </button>
              {arquivos.length > 0 && (
                <ul className="mt-3 space-y-2" aria-label="Arquivos escolhidos">
                  {arquivos.map((arquivo) => {
                    const Icone = tipoDoArquivo(arquivo.name) === "XML" ? FileCode2 : FileText;
                    return (
                      <li key={`${arquivo.name}-${arquivo.size}`} className="flex items-center gap-3 rounded-lg bg-muted px-3 py-2 text-sm">
                        <Icone className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                        <span className="min-w-0 flex-1 truncate">{arquivo.name}</span>
                        <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{tamanhoLegivel(arquivo.size)}</span>
                        <Button type="button" variant="ghost" size="icon" className="h-7 w-7" aria-label={`Tirar ${arquivo.name}`} onClick={() => remover(arquivo)}>
                          <X className="h-4 w-4" />
                        </Button>
                      </li>
                    );
                  })}
                </ul>
              )}
              {recusados.map((motivo) => (
                <p key={motivo} role="alert" className="mt-2 text-sm text-status-bad">{motivo}</p>
              ))}
            </div>
            )}

            {leitura.estado !== "nenhum" && (
              <p role="status" className="flex items-start gap-2 text-sm text-muted-foreground">
                {leitura.estado === "lendo" ? (
                  <><Loader2 className="mt-1 h-4 w-4 shrink-0 animate-spin" aria-hidden="true" /> Lendo o {leitura.origem}…</>
                ) : leitura.estado === "lido" ? (
                  <>
                    <Info className="mt-1 h-4 w-4 shrink-0 text-status-ok" aria-hidden="true" />
                    <span>
                      {leitura.origem === "XML"
                        ? "Campos preenchidos pelo XML. Confira antes de salvar."
                        : "Campos preenchidos pelo PDF. Tipo, número, série, chave e CNPJ vêm da chave de acesso; valor, emissão e emitente vêm do texto do PDF. Confira antes de salvar."}
                      {leitura.avisos.map((aviso) => <span key={aviso} className="block text-status-wait">{aviso}</span>)}
                    </span>
                  </>
                ) : (
                  <>
                    <Info className="mt-1 h-4 w-4 shrink-0 text-status-wait" aria-hidden="true" />
                    <span>{leitura.motivo} Preencha os campos à mão.</span>
                  </>
                )}
              </p>
            )}

            <div className="grid gap-4 sm:grid-cols-[160px_minmax(0,1fr)_96px]">
              <div className="space-y-2">
                <Label htmlFor="nf-tipo">Tipo</Label>
                <Controller
                  control={control}
                  name="tipo_documento"
                  render={({ field }) => (
                    <Select value={field.value} onValueChange={field.onChange}>
                      <SelectTrigger id="nf-tipo"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        {TIPOS_DOCUMENTO.map((tipo) => <SelectItem key={tipo.valor} value={tipo.valor}>{tipo.rotulo}</SelectItem>)}
                      </SelectContent>
                    </Select>
                  )}
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="nf-numero">Número</Label>
                <Input id="nf-numero" autoComplete="off" aria-invalid={Boolean(errors.numero)} {...register("numero")} />
                {errors.numero && <p className="text-sm text-status-bad">{errors.numero.message}</p>}
              </div>
              <div className="space-y-2">
                <Label htmlFor="nf-serie">Série</Label>
                <Input id="nf-serie" autoComplete="off" {...register("serie")} />
                {errors.serie && <p className="text-sm text-status-bad">{errors.serie.message}</p>}
              </div>
            </div>

            <div className="grid gap-4 sm:grid-cols-2">
              <div className="space-y-2">
                <Label htmlFor="nf-data">Emissão</Label>
                <Controller
                  control={control}
                  name="data_emissao"
                  render={({ field }) => (
                    <DateIsoInput id="nf-data" value={field.value ?? ""} onValueChange={field.onChange} onBlur={field.onBlur} wrapperClassName="w-full" />
                  )}
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="nf-valor">Valor total</Label>
                <Controller
                  control={control}
                  name="valor_total"
                  render={({ field }) => (
                    <ValorDecimalInput comPrefixo id="nf-valor" value={field.value ?? 0} onValueChange={(valor) => field.onChange(valor)} />
                  )}
                />
                {errors.valor_total && <p className="text-sm text-status-bad">{errors.valor_total.message}</p>}
              </div>
            </div>

            <div className="space-y-2">
              <Label htmlFor="nf-chave">Chave de acesso</Label>
              <Input id="nf-chave" autoComplete="off" autoCapitalize="characters" className="font-mono" aria-invalid={Boolean(errors.chave_acesso)} {...register("chave_acesso")} />
              {errors.chave_acesso && <p className="text-sm text-status-bad">{errors.chave_acesso.message}</p>}
            </div>

            <div className="grid gap-4 sm:grid-cols-[minmax(0,1fr)_200px]">
              <div className="space-y-2">
                <Label htmlFor="nf-emitente">Emitente</Label>
                <Input id="nf-emitente" autoComplete="off" {...register("emitente_nome")} />
                {errors.emitente_nome && <p className="text-sm text-status-bad">{errors.emitente_nome.message}</p>}
              </div>
              <div className="space-y-2">
                <Label htmlFor="nf-documento">CNPJ ou CPF</Label>
                <Input id="nf-documento" autoComplete="off" autoCapitalize="characters" {...register("emitente_documento")} />
                {errors.emitente_documento && <p className="text-sm text-status-bad">{errors.emitente_documento.message}</p>}
              </div>
            </div>

            {os && !editando ? (
              <p className="text-sm text-muted-foreground">Vinculada a <span className="font-semibold text-foreground">{os.resumo}</span> e ao cliente dela.</p>
            ) : (
              <div className="grid gap-4 sm:grid-cols-[160px_minmax(0,1fr)]">
                <div className="space-y-2">
                  <Label htmlFor="nf-os">OS</Label>
                  <Input id="nf-os" inputMode="numeric" autoComplete="off" placeholder="Nº da OS" value={osNumero} onChange={(evento) => setOsNumero(soDigitos(evento.target.value))} />
                </div>
                <ClienteDaNota valor={cliente} onChange={setCliente} />
              </div>
            )}

            <div className="space-y-2">
              <Label htmlFor="nf-observacao">Observação</Label>
              <Textarea id="nf-observacao" rows={2} {...register("observacao")} />
              {errors.observacao && <p className="text-sm text-status-bad">{errors.observacao.message}</p>}
            </div>

            {erro && <p role="alert" className="text-sm font-medium text-status-bad">{erro}</p>}
          </DialogBody>
          <DialogFooter>
            <Button type="button" variant="outline" disabled={salvando} onClick={() => onOpenChange(false)}>Cancelar</Button>
            <Button type="submit" disabled={salvando || leitura.estado === "lendo"} className="relative min-w-[140px]">
              <span className={cn(salvando && "invisible")}>{editando ? "Salvar" : "Anexar nota"}</span>
              {salvando && <Loader2 className="absolute h-4 w-4 animate-spin" aria-label={editando ? "Salvando" : "Anexando"} />}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
