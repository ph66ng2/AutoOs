/**
 * Linha da tabela e cartão (celular) da lista de equipamentos, memoizados: numa atualização ao
 * vivo só renderiza a linha cuja OS mudou (a lista reaproveita os objetos iguais) ou cuja seleção,
 * destaque ou estado das ações mudou. As ações vêm por um objeto estável (`acoes`) que chama
 * sempre a versão atual da página. A posição na página não é prop (OS nova no topo mudaria a de
 * todas): o Shift+clique acha a posição na hora do clique.
 */
import { memo, useRef, type MouseEvent, type ReactNode } from "react";
import { BarraDeEtapas } from "@/components/equipamentos/BarraDeEtapas";
import { Checkbox } from "@/components/ui/checkbox";
import { TableCell, TableRow } from "@/components/ui/table";
import { classeDestaque, type Destaque } from "@/lib/ao-vivo";
import { formatDatePtBr } from "@/lib/date-utils";
import { cn, formatCurrency } from "@/lib/utils";
import { cliqueEmControle } from "@/pages/equipamentos/selecao-lote";
import { STATUS_LABELS, type Equipamento, type StatusEquipamento } from "@/types";

// O anel é a borda de um ::after dentro da célula. O box-shadow fica por baixo
// do divisor colapsado e, na Ações sticky, o fundo branco cobre o topo.
// border-separate deixa esse divisor fora do anel. O anel segue só o
// :focus-visible do botão .equipment-row-open, então o clique do mouse não
// acende e os botões de Ações continuam fora de um role=button.
const EQUIPMENT_ROW_FOCUS_RING =
  "border-b group-has-[.equipment-row-open:focus-visible]:z-[30] group-has-[.equipment-row-open:focus-visible]:bg-status-work-bg group-has-[.equipment-row-open:focus-visible]:after:pointer-events-none group-has-[.equipment-row-open:focus-visible]:after:absolute group-has-[.equipment-row-open:focus-visible]:after:inset-0 group-has-[.equipment-row-open:focus-visible]:after:z-[1] group-has-[.equipment-row-open:focus-visible]:after:border-y-[3px] group-has-[.equipment-row-open:focus-visible]:after:border-ring group-has-[.equipment-row-open:focus-visible]:after:content-['']";
const EQUIPMENT_ROW_FOCUS_EDGE = `relative ${EQUIPMENT_ROW_FOCUS_RING}`;
const EQUIPMENT_ROW_FOCUS_FIRST = `relative ${EQUIPMENT_ROW_FOCUS_RING} group-has-[.equipment-row-open:focus-visible]:after:border-l-[3px]`;
const EQUIPMENT_ROW_FOCUS_LAST = `${EQUIPMENT_ROW_FOCUS_RING} group-has-[.equipment-row-open:focus-visible]:after:border-r-[3px]`;

/** Ações da página usadas pela linha. O objeto é estável; cada função chama a versão atual. */
export interface AcoesDaLinhaEquipamento {
  abrirDetalhes: (eq: Equipamento) => void;
  alternarSelecao: (eq: Equipamento, marcar: boolean) => void;
  /** Ctrl/Shift+clique: devolve true quando o clique virou seleção. */
  cliqueDeSelecao: (event: MouseEvent, eq: Equipamento) => boolean;
  cliqueNoCheckbox: (event: MouseEvent<HTMLInputElement>, eq: Equipamento) => void;
  renderAcoes: (eq: Equipamento) => ReactNode;
}

export interface LinhaEquipamentoProps {
  eq: Equipamento;
  selecionado: boolean;
  destaque: Destaque | undefined;
  /**
   * Muda quando muda o que os botões de ação mostram fora da OS (gravando, permissões):
   * só existe para a linha memoizada renderizar de novo nesses casos.
   */
  versaoAcoes: string;
  acoes: AcoesDaLinhaEquipamento;
}

export const CartaoEquipamento = memo(function CartaoEquipamento({ eq, selecionado, destaque, acoes }: LinhaEquipamentoProps) {
  const intervaloNoClique = useRef(false);
  return (
    <li data-chave-ao-vivo={eq.id ?? undefined} className={cn("space-y-3 rounded-xl border p-4 transition-colors duration-lenta", classeDestaque(destaque))}>
      <div className="flex items-start justify-between gap-3">
        <Checkbox
          className="mt-1"
          aria-label={`Selecionar OS #${eq.id} (${eq.marca} ${eq.modelo})`}
          checked={selecionado}
          onClick={(event) => {
            intervaloNoClique.current = event.shiftKey;
            acoes.cliqueNoCheckbox(event, eq);
          }}
          onCheckedChange={(marcado) => {
            if (intervaloNoClique.current) {
              intervaloNoClique.current = false;
              return;
            }
            acoes.alternarSelecao(eq, marcado);
          }}
        />
        <button
          type="button"
          className="min-w-0 text-left"
          aria-label={`Abrir detalhes de ${eq.marca} ${eq.modelo}`}
          onClick={(event) => {
            if (acoes.cliqueDeSelecao(event, eq)) return;
            acoes.abrirDetalhes(eq);
          }}
        >
          <span className="block truncate font-semibold">{eq.marca} {eq.modelo}</span>
          <span className="block truncate font-mono text-xs text-muted-foreground">{eq.serial_number}</span>
        </button>
        <span className="shrink-0 text-sm font-semibold tabular-nums">
          {eq.valor_orcamento != null && eq.valor_orcamento > 0 ? formatCurrency(eq.valor_orcamento) : <span className="font-normal text-muted-foreground">—</span>}
        </span>
      </div>
      <div className="space-y-1.5">
        <p className="truncate text-sm">
          {eq.cliente_nome || "—"}
          <span className="text-muted-foreground"> · entrada {formatDatePtBr(eq.data_entrada)}</span>
        </p>
        <p className="text-sm font-medium">{STATUS_LABELS[eq.status as StatusEquipamento] || eq.status}</p>
        <BarraDeEtapas status={eq.status} />
      </div>
      <div className="flex justify-end">{acoes.renderAcoes(eq)}</div>
    </li>
  );
});

export const LinhaEquipamento = memo(function LinhaEquipamento({ eq, selecionado, destaque, acoes }: LinhaEquipamentoProps) {
  const intervaloNoClique = useRef(false);
  return (
    <TableRow
      data-chave-ao-vivo={eq.id ?? undefined}
      aria-selected={selecionado}
      // Linhas de 56px (DS, Tabela): altura fixa em index.css ([data-linha-56]) e respiro menor nas células.
      data-linha-56=""
      className={cn("group cursor-pointer transition-colors duration-lenta aria-selected:bg-primary/5 [&>td]:py-1.5", classeDestaque(destaque))}
      // Shift+clique não seleciona texto da tabela no caminho.
      onMouseDown={(event) => { if (event.shiftKey && !cliqueEmControle(event.target, event.currentTarget)) event.preventDefault(); }}
      onClick={(event) => {
        if (!cliqueEmControle(event.target, event.currentTarget) && acoes.cliqueDeSelecao(event, eq)) return;
        acoes.abrirDetalhes(eq);
      }}
    >
      <TableCell className={`w-10 pr-0 ${EQUIPMENT_ROW_FOCUS_FIRST}`} onClick={(event) => event.stopPropagation()}>
        <Checkbox
          aria-label={`Selecionar OS #${eq.id} (${eq.marca} ${eq.modelo})`}
          checked={selecionado}
          onClick={(event) => {
            intervaloNoClique.current = event.shiftKey;
            acoes.cliqueNoCheckbox(event, eq);
          }}
          onCheckedChange={(marcado) => {
            if (intervaloNoClique.current) {
              intervaloNoClique.current = false;
              return;
            }
            acoes.alternarSelecao(eq, marcado);
          }}
        />
      </TableCell>
      <TableCell className={`overflow-hidden ${EQUIPMENT_ROW_FOCUS_EDGE}`}>
        <div className="min-w-0">
          <button
            type="button"
            className="equipment-row-open block w-full min-w-0 cursor-pointer truncate border-0 bg-transparent p-0 text-left font-semibold text-inherit focus-visible:outline-none"
            aria-label={`Abrir detalhes de ${eq.marca} ${eq.modelo}`}
            data-abre-linha
            onClick={(event) => {
              event.stopPropagation();
              if (acoes.cliqueDeSelecao(event, eq)) return;
              acoes.abrirDetalhes(eq);
            }}
          >
            <span className="block truncate" title={`${eq.marca} ${eq.modelo} · ${eq.tipo}`}>{eq.marca} {eq.modelo}</span>
          </button>
          <p className="truncate font-mono text-xs text-muted-foreground" title={eq.serial_number}>{eq.serial_number}</p>
        </div>
      </TableCell>
      <TableCell className={`overflow-hidden ${EQUIPMENT_ROW_FOCUS_EDGE}`}>
        {eq.cliente_nome ? (
          <div className="min-w-0">
            <span className="block truncate text-sm" title={eq.cliente_nome}>{eq.cliente_nome}</span>
            {(eq.responsavel_nome || eq.cliente_telefone) && (
              <p className="truncate text-xs text-muted-foreground" title={eq.responsavel_nome || eq.cliente_telefone || undefined}>{eq.responsavel_nome || eq.cliente_telefone}</p>
            )}
          </div>
        ) : <span className="text-muted-foreground">—</span>}
      </TableCell>
      <TableCell className={`overflow-hidden ${EQUIPMENT_ROW_FOCUS_EDGE}`}>
        <div className="min-w-0 space-y-1.5">
          <span className="block truncate text-sm font-medium">
            {STATUS_LABELS[eq.status as StatusEquipamento] || eq.status}
          </span>
          {/* Com resposta do cliente, o aviso fica no lugar da barra: a linha não cresce além de 56px. */}
          {eq.status === "AGUARDANDO_APROVACAO" &&
            (eq.resposta_cliente === "APROVAR" || eq.resposta_cliente === "RECUSAR") ? (
              <div className="flex max-w-full items-center truncate rounded-full border border-status-work/30 bg-status-work-bg px-2 text-xs font-medium leading-4 text-status-work">
                Cliente respondeu: {eq.resposta_cliente === "APROVAR" ? "aprovou" : "recusou"} — {
                  eq.resposta_cliente_situacao === "EM_CORRECAO" ? "em prazo de correção"
                    : eq.resposta_cliente_situacao === "PROCESSANDO" ? "aguardando efetivação automática"
                      : eq.resposta_cliente_situacao === "PENDENTE_EQUIPE" ? "efetivação falhou, confira"
                        : "aguardando conferência"}
              </div>
            ) : (
              <BarraDeEtapas status={eq.status} />
            )}
        </div>
      </TableCell>
      <TableCell className={`overflow-hidden text-sm text-muted-foreground ${EQUIPMENT_ROW_FOCUS_EDGE}`}>
        <span className="block break-words" title={eq.tecnico_nome ?? undefined}>{eq.tecnico_nome || "—"}</span>
      </TableCell>
      <TableCell className={`overflow-hidden text-sm text-muted-foreground tabular-nums ${EQUIPMENT_ROW_FOCUS_EDGE}`}>
        <span className="block truncate" title={`Entrada em ${formatDatePtBr(eq.data_entrada)} · última alteração: ${formatDatePtBr(eq.atualizado_em || eq.criado_em)}`}>{formatDatePtBr(eq.data_entrada).slice(0, 5)}</span>
      </TableCell>
      <TableCell className={`overflow-hidden text-right text-sm font-semibold tabular-nums ${EQUIPMENT_ROW_FOCUS_EDGE}`}>
        {eq.valor_orcamento != null && eq.valor_orcamento > 0 ? formatCurrency(eq.valor_orcamento) : <span className="font-normal text-muted-foreground">—</span>}
      </TableCell>
      <TableCell
        className={`sticky right-0 z-10 w-[15.5rem] min-w-[15.5rem] bg-card text-right group-hover:bg-muted/50 ${EQUIPMENT_ROW_FOCUS_LAST}`}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => event.stopPropagation()}
      >
        <div className="flex justify-end">
          {acoes.renderAcoes(eq)}
        </div>
      </TableCell>
    </TableRow>
  );
});
