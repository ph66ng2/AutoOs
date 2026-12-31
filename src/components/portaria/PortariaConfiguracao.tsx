/** Aba Configuração: liga/desliga, modo observação, números da Meta, tempos, horário e feriados. */
import { useEffect, useMemo, useState, type FormEvent } from "react";
import { Plus, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { DateIsoInput } from "@/components/ui/date-iso-input";
import { CarregandoSkeleton, SkeletonFormulario } from "@/components/ui/skeleton";
import { ErroDaLista } from "@/components/portaria/Etiquetas";
import { usePortariaConfig } from "@/hooks/usePortaria";
import { useNotification } from "@/hooks/useNotification";
import { useAvisoAoSair } from "@/hooks/useAvisoAoSair";
import { formatDatePtBr } from "@/lib/date-utils";
import {
  DATA_ISO,
  DIAS_SEMANA,
  MAX_FAIXAS_POR_DIA,
  ROTULO_DIA,
  diasParaHorario,
  horarioParaDias,
  validarHorario,
  type DiaSemana,
  type HorarioPorDia,
} from "@/lib/portaria";
import type { PortariaConfig } from "@/types";

/** Mesmos padrões da migration 0074 (portaria nasce desligada e em observação). */
const PADRAO = {
  phoneNumberId: "",
  wabaId: "",
  flowId: "",
  ativa: false,
  modoObservacao: true,
  fuso: "America/Bahia",
  horario: { seg_sex: [["08:00", "12:00"], ["13:00", "17:00"]] },
  feriados: [] as string[],
  atrasoPrimeiraRespostaS: 20,
  sessaoExpiraHoras: 24,
  lembreteAposMin: 30,
  retencaoMeses: 12,
};

type Formulario = {
  phoneNumberId: string;
  wabaId: string;
  flowId: string;
  ativa: boolean;
  modoObservacao: boolean;
  fuso: string;
  dias: HorarioPorDia;
  feriados: string[];
  atraso: string;
  expira: string;
  lembrete: string;
  retencao: string;
};

function paraFormulario(config: PortariaConfig | null): Formulario {
  const base = config ?? PADRAO;
  return {
    phoneNumberId: base.phoneNumberId,
    wabaId: base.wabaId ?? "",
    flowId: base.flowId ?? "",
    ativa: base.ativa,
    modoObservacao: base.modoObservacao,
    fuso: base.fuso,
    dias: horarioParaDias(base.horario),
    feriados: [...base.feriados].sort(),
    atraso: String(base.atrasoPrimeiraRespostaS),
    expira: String(base.sessaoExpiraHoras),
    lembrete: String(base.lembreteAposMin),
    retencao: String(base.retencaoMeses),
  };
}

const NUMERICOS: { campo: "atraso" | "expira" | "lembrete" | "retencao"; rotulo: string; min: number; max: number }[] = [
  { campo: "atraso", rotulo: "Atraso da primeira resposta (s)", min: 0, max: 600 },
  { campo: "expira", rotulo: "Expiração da sessão (h)", min: 1, max: 168 },
  { campo: "lembrete", rotulo: "Lembrete após (min)", min: 5, max: 1440 },
  { campo: "retencao", rotulo: "Retenção (meses)", min: 1, max: 60 },
];

function validar(f: Formulario): string | null {
  if (!/^\d{1,40}$/.test(f.phoneNumberId.trim())) return "Informe o identificador do número de WhatsApp (só números).";
  if (f.wabaId.trim() && !/^\d{1,40}$/.test(f.wabaId.trim())) return "O identificador da conta do WhatsApp tem só números.";
  if (f.flowId.trim() && !/^\d{1,40}$/.test(f.flowId.trim())) return "O identificador do formulário do WhatsApp tem só números.";
  if (!f.fuso.trim()) return "Informe o fuso horário.";
  for (const { campo, rotulo, min, max } of NUMERICOS) {
    const n = Number(f[campo]);
    if (!Number.isInteger(n) || n < min || n > max) return `${rotulo}: de ${min} a ${max}.`;
  }
  if (f.feriados.some((d) => !DATA_ISO.test(d))) return "Há um feriado com data inválida.";
  return validarHorario(f.dias);
}

function mesmoFormulario(a: Formulario, b: Formulario): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

function ehConflito(mensagem: string): boolean {
  return mensagem.includes("Conflito de concorrência");
}

export function PortariaConfiguracao({ podeEditar }: { podeEditar: boolean }) {
  const { config, loading, error, salvar, recarregar } = usePortariaConfig();
  // `base` é o que veio do banco; o formulário está "sujo" quando difere dela.
  const [base, setBase] = useState<Formulario>(() => paraFormulario(null));
  const [form, setForm] = useState<Formulario>(base);
  const [novoFeriado, setNovoFeriado] = useState("");
  const [salvando, setSalvando] = useState(false);
  const [erro, setErro] = useState<string | null>(null);
  const notificacao = useNotification();

  useEffect(() => {
    if (loading) return;
    const carregado = paraFormulario(config);
    setBase(carregado);
    setForm(carregado);
    setNovoFeriado("");
  }, [config, loading]);

  const sujo = useMemo(
    () => podeEditar && (!mesmoFormulario(form, base) || novoFeriado !== ""),
    [podeEditar, form, base, novoFeriado],
  );
  // Dentro do escopo da página: só informa; trocar de aba, menu e voltar perguntam antes.
  useAvisoAoSair(sujo);

  if (loading) return <CarregandoSkeleton rotulo="Carregando configuração"><SkeletonFormulario /></CarregandoSkeleton>;
  if (error) return <ErroDaLista titulo="Não foi possível carregar a configuração" erro={error} onTentar={() => void recarregar()} />;

  const mudar = <K extends keyof Formulario>(campo: K, valor: Formulario[K]) => setForm((atual) => ({ ...atual, [campo]: valor }));
  const mudarDia = (dia: DiaSemana, faixas: HorarioPorDia[DiaSemana]) => setForm((atual) => ({ ...atual, dias: { ...atual.dias, [dia]: faixas } }));

  function adicionarFeriado() {
    if (!DATA_ISO.test(novoFeriado)) return;
    setForm((atual) => ({ ...atual, feriados: [...new Set([...atual.feriados, novoFeriado])].sort() }));
    setNovoFeriado("");
  }

  async function enviar(evento: FormEvent) {
    evento.preventDefault();
    const problema = validar(form);
    if (problema) {
      setErro(problema);
      return;
    }
    setSalvando(true);
    setErro(null);
    try {
      await salvar({
        phoneNumberId: form.phoneNumberId.trim(),
        wabaId: form.wabaId.trim() || null,
        flowId: form.flowId.trim() || null,
        ativa: form.ativa,
        modoObservacao: form.modoObservacao,
        fuso: form.fuso.trim(),
        horario: diasParaHorario(form.dias),
        feriados: form.feriados,
        atrasoPrimeiraRespostaS: Number(form.atraso),
        sessaoExpiraHoras: Number(form.expira),
        lembreteAposMin: Number(form.lembrete),
        retencaoMeses: Number(form.retencao),
        // Token da configuração que este formulário carregou: outro computador que salvou antes
        // faz o backend recusar em vez de sobrescrever (ex.: religar uma portaria desligada).
        atualizadoEm: config?.atualizadoEm ?? null,
      });
      notificacao.success("Triagem WhatsApp", "Configuração da triagem salva.", "Salvar configuração");
    } catch (cause) {
      setErro(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSalvando(false);
    }
  }

  const travado = !podeEditar;
  const situacao = !form.ativa ? "Desligada" : form.modoObservacao ? "Em observação" : "Respondendo clientes";

  return (
    <form onSubmit={(evento) => void enviar(evento)} className="space-y-6" aria-label="Configuração da triagem WhatsApp">
      <fieldset disabled={travado} className="space-y-6">
        <section className="space-y-3 rounded-xl border p-4">
          <div className="flex items-center justify-between gap-3">
            <h3 className="font-bold">Situação</h3>
            <span className="text-sm font-semibold text-muted-foreground" aria-live="polite">{situacao}</span>
          </div>
          <div className="flex items-start gap-3">
            <Switch id="portaria-ativa" label="Triagem ativa" checked={form.ativa} disabled={travado} onCheckedChange={(v) => mudar("ativa", v)} />
            <div>
              <Label htmlFor="portaria-ativa">Triagem ativa</Label>
              <p className="text-sm text-muted-foreground">Desligada, o bot só registra as conversas e nunca responde.</p>
            </div>
          </div>
          <div className="flex items-start gap-3">
            <Switch id="portaria-observacao" label="Modo observação" checked={form.modoObservacao} disabled={travado} onCheckedChange={(v) => mudar("modoObservacao", v)} />
            <div>
              <Label htmlFor="portaria-observacao">Modo observação</Label>
              <p className="text-sm text-muted-foreground">Em observação, o bot registra e classifica as conversas sem responder ninguém. Use para conferir antes de liberar as respostas.</p>
            </div>
          </div>
        </section>

        <section className="space-y-3">
          <h3 className="font-bold">WhatsApp (Meta)</h3>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <Campo id="portaria-phone" rotulo="Identificador do número de WhatsApp" valor={form.phoneNumberId} onChange={(v) => mudar("phoneNumberId", v)} mono />
            <Campo id="portaria-waba" rotulo="Identificador da conta do WhatsApp" valor={form.wabaId} onChange={(v) => mudar("wabaId", v)} mono />
            <Campo id="portaria-flow" rotulo="Identificador do formulário do WhatsApp" valor={form.flowId} onChange={(v) => mudar("flowId", v)} mono />
            <Campo id="portaria-fuso" rotulo="Fuso horário" valor={form.fuso} onChange={(v) => mudar("fuso", v)} />
          </div>
        </section>

        <section className="space-y-3">
          <h3 className="font-bold">Tempos</h3>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            {NUMERICOS.map(({ campo, rotulo, min, max }) => (
              <Campo key={campo} id={`portaria-${campo}`} rotulo={rotulo} valor={form[campo]} onChange={(v) => mudar(campo, v)} tipo="number" min={min} max={max} />
            ))}
          </div>
        </section>

        <section className="space-y-3">
          <h3 className="font-bold">Horário comercial</h3>
          <p className="text-sm text-muted-foreground">Um intervalo entre duas faixas conta como almoço; dia sem faixa ou feriado, fora do horário.</p>
          <div className="divide-y rounded-xl border">
            {DIAS_SEMANA.map((dia) => (
              <LinhaDoDia key={dia} dia={dia} faixas={form.dias[dia]} travado={travado} onChange={(faixas) => mudarDia(dia, faixas)} />
            ))}
          </div>
        </section>

        <section className="space-y-3">
          <h3 className="font-bold">Feriados</h3>
          <div className="flex flex-wrap items-end gap-2">
            <div className="space-y-2">
              <Label htmlFor="portaria-novo-feriado">Data</Label>
              <DateIsoInput id="portaria-novo-feriado" value={novoFeriado} onValueChange={setNovoFeriado} className="h-10" />
            </div>
            <Button type="button" variant="outline" className="h-10" disabled={!DATA_ISO.test(novoFeriado)} onClick={adicionarFeriado}>
              <Plus className="mr-2 h-4 w-4" aria-hidden="true" /> Adicionar feriado
            </Button>
          </div>
          {form.feriados.length === 0 ? (
            <p className="text-sm text-muted-foreground">Nenhum feriado cadastrado.</p>
          ) : (
            <ul className="flex flex-wrap gap-2" aria-label="Feriados">
              {form.feriados.map((data) => (
                <li key={data} className="inline-flex items-center gap-1 rounded-full border bg-muted/40 py-1 pl-3 pr-1 text-sm">
                  <time dateTime={data}>{formatDatePtBr(data)}</time>
                  {!travado && (
                    <button
                      type="button"
                      className="rounded-full p-1 text-muted-foreground hover:bg-muted hover:text-foreground"
                      aria-label={`Remover feriado ${formatDatePtBr(data)}`}
                      onClick={() => mudar("feriados", form.feriados.filter((d) => d !== data))}
                    >
                      <X className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  )}
                </li>
              ))}
            </ul>
          )}
        </section>
      </fieldset>

      {erro && (
        <div role="alert" className="flex flex-wrap items-center gap-3 text-sm text-destructive">
          <span className="whitespace-pre-line">{erro}</span>
          {ehConflito(erro) && (
            <Button type="button" variant="outline" size="sm" onClick={() => { setErro(null); void recarregar(); }}>
              Recarregar configuração
            </Button>
          )}
        </div>
      )}
      {podeEditar && (
        <div className="flex justify-end">
          <Button type="submit" disabled={salvando}>Salvar configuração</Button>
        </div>
      )}
    </form>
  );
}

function Campo({ id, rotulo, valor, onChange, tipo = "text", min, max, mono }: {
  id: string; rotulo: string; valor: string; onChange: (v: string) => void; tipo?: "text" | "number"; min?: number; max?: number; mono?: boolean;
}) {
  return (
    <div className="space-y-2">
      <Label htmlFor={id} className={mono ? "font-mono" : undefined}>{rotulo}</Label>
      <Input id={id} type={tipo} min={min} max={max} inputMode={tipo === "number" || mono ? "numeric" : undefined} value={valor} onChange={(e) => onChange(e.target.value)} className={mono ? "font-mono" : undefined} />
    </div>
  );
}

function LinhaDoDia({ dia, faixas, travado, onChange }: { dia: DiaSemana; faixas: [string, string][]; travado: boolean; onChange: (faixas: [string, string][]) => void }) {
  const trocar = (i: number, lado: 0 | 1, valor: string) =>
    onChange(faixas.map((faixa, j) => (j === i ? (lado === 0 ? [valor, faixa[1]] : [faixa[0], valor]) : faixa)));
  return (
    <div className="flex flex-wrap items-center gap-3 px-4 py-3" role="group" aria-label={ROTULO_DIA[dia]}>
      <span className="w-20 text-sm font-semibold">{ROTULO_DIA[dia]}</span>
      {faixas.length === 0 && <span className="text-sm text-muted-foreground">Fechado</span>}
      {faixas.map(([inicio, fim], i) => (
        <span key={i} className="inline-flex items-center gap-1">
          <Input type="time" aria-label={`${ROTULO_DIA[dia]}: início da faixa ${i + 1}`} value={inicio} onChange={(e) => trocar(i, 0, e.target.value)} className="h-9 w-[7.5rem]" />
          <span className="text-muted-foreground" aria-hidden="true">–</span>
          <Input type="time" aria-label={`${ROTULO_DIA[dia]}: fim da faixa ${i + 1}`} value={fim} onChange={(e) => trocar(i, 1, e.target.value)} className="h-9 w-[7.5rem]" />
          {!travado && (
            <Button type="button" variant="ghost" size="sm" className="h-9 px-2" aria-label={`Remover faixa ${i + 1} de ${ROTULO_DIA[dia]}`} onClick={() => onChange(faixas.filter((_, j) => j !== i))}>
              <Trash2 className="mr-2 h-4 w-4" aria-hidden="true" /> Remover
            </Button>
          )}
        </span>
      ))}
      {!travado && faixas.length < MAX_FAIXAS_POR_DIA && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="h-9 text-primary"
          aria-label={`Adicionar faixa em ${ROTULO_DIA[dia]}`}
          onClick={() => onChange([...faixas, faixas.length > 0 ? [faixas[faixas.length - 1][1], "18:00"] : ["08:00", "17:00"]])}
        >
          <Plus className="mr-1 h-4 w-4" aria-hidden="true" /> Faixa
        </Button>
      )}
    </div>
  );
}
