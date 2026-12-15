-- 0070: aviso de OS aberta pela fila de WhatsApp (tipo `os_aberta`).
--
-- Quando uma OS é criada, o desktop enfileira um aviso `os_aberta` (modelo da Cloud API de mesmo
-- nome) só no envio central com Cloud API. O pedido não é de orçamento (sem `versao_id`) e a
-- chave do evento é `o:<equipamento_id>`: no máximo um pedido por OS, mesmo com repetição.
-- O processador só envia enquanto a OS não passou da recepção (RECEBIDO ou EM_VERIFICACAO).

-- Tipos aceitos. `orcamento_decisao` continua barrado por `chk_envios_whatsapp_sem_link_decisao` (0037).
ALTER TABLE envios_whatsapp_pedidos DROP CONSTRAINT IF EXISTS chk_envios_whatsapp_pedidos_tipo;
ALTER TABLE envios_whatsapp_pedidos
    ADD CONSTRAINT chk_envios_whatsapp_pedidos_tipo
    CHECK (tipo IN ('orcamento_informativo', 'orcamento_decisao', 'equipamento_pronto', 'codigo_verificacao', 'os_aberta'));

-- Chave do evento: `o:` só para a abertura da OS.
ALTER TABLE envios_whatsapp_pedidos DROP CONSTRAINT IF EXISTS chk_envios_whatsapp_pedidos_chave;
ALTER TABLE envios_whatsapp_pedidos
    ADD CONSTRAINT chk_envios_whatsapp_pedidos_chave
    CHECK (chave_evento ~ '^(v|s):[0-9]+$' OR (tipo = 'os_aberta' AND chave_evento ~ '^o:[0-9]+$'));

-- `chk_envios_whatsapp_pedidos_versao` (0033) já exige `versao_id` nulo fora do orçamento.

-- Reserva atômica, igual à 0034, com a validade de cada tipo explícita. `valido` diz se o
-- evento ainda existe: orçamento não editado, equipamento ainda PRONTO, OS ainda na recepção.
CREATE OR REPLACE FUNCTION public.reservar_envios_whatsapp(
    p_instancia TEXT,
    p_limite INTEGER DEFAULT 10
)
RETURNS TABLE (
    tentativa_id BIGINT,
    empresa_id INTEGER,
    equipamento_id INTEGER,
    tipo TEXT,
    mensagem_payload JSONB,
    valido BOOLEAN
)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
BEGIN
    IF p_instancia IS NULL OR btrim(p_instancia) = '' OR char_length(p_instancia) > 80 THEN
        RAISE EXCEPTION 'INSTANCIA_INVALIDA';
    END IF;
    IF p_limite < 1 OR p_limite > 50 THEN
        RAISE EXCEPTION 'LIMITE_INVALIDO';
    END IF;

    RETURN QUERY
    WITH candidatas AS (
        SELECT t.id
        FROM public.envios_whatsapp_tentativas t
        WHERE t.estado = 'PENDENTE'
        ORDER BY t.id
        FOR UPDATE SKIP LOCKED
        LIMIT p_limite
    ), reservadas AS (
        UPDATE public.envios_whatsapp_tentativas t
        SET estado = 'PREPARANDO', reservado_em = statement_timestamp(), reservado_por = p_instancia
        FROM candidatas c
        WHERE t.id = c.id
        RETURNING t.id, t.empresa_id AS t_empresa, t.mensagem_payload AS t_payload, t.pedido_id
    )
    SELECT r.id, r.t_empresa, p.equipamento_id, p.tipo, r.t_payload,
           CASE
               WHEN p.tipo = 'equipamento_pronto' THEN EXISTS (
                   SELECT 1 FROM public.equipamentos e
                   WHERE e.id = p.equipamento_id AND e.empresa_id = p.empresa_id
                     AND e.status = 'PRONTO'
                     AND 's:' || (EXTRACT(EPOCH FROM e.status_alterado_em) * 1000000)::BIGINT = p.chave_evento)
               WHEN p.tipo = 'os_aberta' THEN EXISTS (
                   SELECT 1 FROM public.equipamentos e
                   WHERE e.id = p.equipamento_id AND e.empresa_id = p.empresa_id
                     AND e.status IN ('RECEBIDO', 'EM_VERIFICACAO'))
               WHEN p.tipo = 'orcamento_informativo' THEN EXISTS (
                   SELECT 1 FROM public.orcamento_versoes v
                   JOIN public.equipamentos e ON e.id = v.equipamento_id AND e.empresa_id = v.empresa_id
                   WHERE v.id = p.versao_id AND v.encerrada_em IS NULL
                     AND e.status = 'AGUARDANDO_APROVACAO')
               ELSE FALSE
           END
           -- Opt-in reconferido no envio: se o cliente recusou WhatsApp depois de o pedido entrar
           -- na fila, a tentativa é inválida e não é enviada. Sem cliente vinculado vale o padrão.
           AND NOT EXISTS (
               SELECT 1 FROM public.equipamentos e
               JOIN public.clientes c ON c.id = e.cliente_id AND c.empresa_id = e.empresa_id
               WHERE e.id = p.equipamento_id AND e.empresa_id = p.empresa_id
                 AND c.receber_whatsapp = FALSE)
    FROM reservadas r
    JOIN public.envios_whatsapp_pedidos p ON p.id = r.pedido_id
    ORDER BY r.id;
END;
$$;
