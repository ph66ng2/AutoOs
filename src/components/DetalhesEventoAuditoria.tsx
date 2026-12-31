import { resumirDetalhesAuditoria } from "@/lib/eventos-auditoria";
import type { SecurityAuditEvent } from "@/types";

export function DetalhesEventoAuditoria({ evento }: { evento: SecurityAuditEvent }) {
  const resumo = resumirDetalhesAuditoria(evento.event_type, evento.details);
  return (
    <div className="text-sm text-muted-foreground">
      {resumo && <p>{resumo}</p>}
      <details>
        <summary className="cursor-pointer">Detalhes técnicos</summary>
        <p className="break-all font-mono text-xs">{evento.event_type}</p>
        {evento.details && <p className="whitespace-pre-wrap break-words">{evento.details}</p>}
      </details>
    </div>
  );
}
