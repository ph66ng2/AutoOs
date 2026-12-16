-- Venda avulsa na fila central e janela de atendimento por número comercial.
CREATE UNIQUE INDEX IF NOT EXISTS uq_orcamentos_insumos_id_empresa
    ON orcamentos_insumos (id, empresa_id);

ALTER TABLE envios_whatsapp_pedidos ALTER COLUMN equipamento_id DROP NOT NULL;
ALTER TABLE envios_whatsapp_pedidos ADD COLUMN IF NOT EXISTS orcamento_insumos_id INTEGER;
DO $$
BEGIN
    ALTER TABLE envios_whatsapp_pedidos ADD CONSTRAINT fk_envios_whatsapp_pedidos_venda
        FOREIGN KEY (orcamento_insumos_id, empresa_id)
        REFERENCES orcamentos_insumos (id, empresa_id) ON DELETE CASCADE;
EXCEPTION WHEN duplicate_object THEN NULL;
END;
$$;

ALTER TABLE envios_whatsapp_pedidos
    DROP CONSTRAINT IF EXISTS chk_envios_whatsapp_pedidos_tipo,
    DROP CONSTRAINT IF EXISTS chk_envios_whatsapp_pedidos_chave,
    DROP CONSTRAINT IF EXISTS chk_envios_whatsapp_pedidos_alvo;
ALTER TABLE envios_whatsapp_pedidos
    ADD CONSTRAINT chk_envios_whatsapp_pedidos_tipo CHECK (tipo IN (
        'orcamento_informativo', 'orcamento_decisao', 'equipamento_pronto', 'codigo_verificacao', 'os_aberta', 'orcamento_venda'
    )),
    ADD CONSTRAINT chk_envios_whatsapp_pedidos_chave CHECK (
        (tipo = 'orcamento_venda' AND chave_evento ~ '^i:[0-9a-f-]{36}$')
        OR (tipo <> 'orcamento_venda' AND chave_evento ~ '^(v|s):[0-9]+$')
        OR (tipo = 'os_aberta' AND chave_evento ~ '^o:[0-9]+$')
    ),
    ADD CONSTRAINT chk_envios_whatsapp_pedidos_alvo CHECK (
        CASE WHEN tipo = 'orcamento_venda' THEN equipamento_id IS NULL AND orcamento_insumos_id IS NOT NULL
        ELSE equipamento_id IS NOT NULL AND orcamento_insumos_id IS NULL END
    );

CREATE UNIQUE INDEX IF NOT EXISTS ux_envios_whatsapp_pedidos_evento_venda
    ON envios_whatsapp_pedidos (empresa_id, chave_evento) WHERE orcamento_insumos_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_envios_whatsapp_pedidos_venda
    ON envios_whatsapp_pedidos (empresa_id, orcamento_insumos_id, id DESC) WHERE orcamento_insumos_id IS NOT NULL;

ALTER TABLE envios_whatsapp_tentativas
    ADD COLUMN IF NOT EXISTS caminho_venda TEXT CHECK (caminho_venda IN ('LIVRE', 'MODELO')),
    ADD COLUMN IF NOT EXISTS motivo_modelo_venda TEXT CHECK (motivo_modelo_venda IN ('JANELA_FECHADA', 'META_131047')),
    ADD COLUMN IF NOT EXISTS texto_resumido_venda BOOLEAN;

-- O telefone é guardado na forma normalizada, sem nome, conteúdo ou wamid. O phone_number_id
-- impede que a janela antiga seja usada se a empresa trocar de número comercial.
CREATE TABLE IF NOT EXISTS whatsapp_ultima_entrada (
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    phone_number_id TEXT NOT NULL,
    telefone TEXT NOT NULL,
    ultima_mensagem_em TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (empresa_id, phone_number_id, telefone)
);
ALTER TABLE whatsapp_ultima_entrada ENABLE ROW LEVEL SECURITY;
REVOKE ALL ON TABLE whatsapp_ultima_entrada FROM PUBLIC;

-- Contexto comum à prévia, ao pedido e à revalidação do processador. A validade da janela
-- segue o instante do evento assinado, com 30 minutos de margem.
CREATE OR REPLACE FUNCTION public.whatsapp_venda_contexto(p_empresa INTEGER, p_venda INTEGER)
RETURNS TABLE (
    versao TIMESTAMPTZ, status TEXT, telefone TEXT, nome TEXT, numero TEXT,
    phone_number_id TEXT, janela_ate TIMESTAMPTZ, motivo TEXT
)
LANGUAGE sql STABLE
SET search_path = pg_catalog, public
AS $$
    SELECT o.atualizado_em, o.status, tel.numero,
           COALESCE(NULLIF(btrim(ct.nome), ''),
               CASE WHEN c.tipo_pessoa = 'PJ' THEN COALESCE(NULLIF(btrim(c.nome_fantasia), ''),
                   NULLIF(btrim(c.razao_social), '')) END, NULLIF(btrim(c.nome), ''), 'Cliente'),
           'OI-' || o.numero, cfg.cloud_phone_number_id,
           u.ultima_mensagem_em + interval '23 hours 30 minutes',
           CASE
               WHEN o.status NOT IN ('RASCUNHO', 'ENVIADO') THEN 'O orçamento já foi decidido ou encerrado.'
               WHEN c.id IS NULL OR c.receber_whatsapp IS DISTINCT FROM TRUE THEN 'O cliente não autorizou receber WhatsApp.'
               WHEN tel.numero IS NULL THEN 'O cliente e o contato não têm um telefone válido para WhatsApp.'
               WHEN cfg.cloud_phone_number_id IS NULL THEN 'A empresa não está configurada para a API oficial do WhatsApp.'
           END
    FROM public.orcamentos_insumos o
    LEFT JOIN public.clientes c ON c.id = o.cliente_id AND c.empresa_id = o.empresa_id
    LEFT JOIN public.cliente_contatos ct
      ON ct.id = o.contato_id AND ct.empresa_id = o.empresa_id AND ct.cliente_id = c.id AND ct.ativo
    CROSS JOIN LATERAL (
        SELECT regexp_replace(COALESCE(NULLIF(btrim(ct.telefone), ''), c.telefone, ''), '[^0-9]', '', 'g') AS digits
    ) d
    CROSS JOIN LATERAL (
        SELECT CASE WHEN length(d.digits) IN (10, 11) THEN '55' || d.digits
                    WHEN d.digits ~ '^55[0-9]{10,11}$' THEN d.digits END AS numero
    ) tel
    LEFT JOIN public.envio_whatsapp_config_empresa cfg ON cfg.empresa_id = o.empresa_id
      AND cfg.provedor = 'CLOUD_API' AND cfg.cloud_phone_number_id ~ '^[0-9]+$'
    LEFT JOIN public.whatsapp_ultima_entrada u ON u.empresa_id = o.empresa_id
      AND u.phone_number_id = cfg.cloud_phone_number_id
      AND u.telefone = public.autoos_whatsapp_chave_telefone(tel.numero)
    WHERE o.empresa_id = p_empresa AND o.id = p_venda;
$$;

CREATE OR REPLACE FUNCTION public.whatsapp_venda_status(p_empresa INTEGER, p_venda INTEGER)
RETURNS JSONB
LANGUAGE sql STABLE
SET search_path = pg_catalog, public
AS $$
    SELECT jsonb_build_object(
        'motivo', c.motivo, 'versao', c.versao::TEXT, 'nome', c.nome, 'numero', c.numero,
        'telefone', c.telefone, 'janela_ate', CASE WHEN c.janela_ate > statement_timestamp() THEN c.janela_ate END,
        'tentativa', ultima.tentativa
    )
    FROM public.whatsapp_venda_contexto(p_empresa, p_venda) c
    LEFT JOIN LATERAL (
        SELECT jsonb_build_object(
            'id', t.id, 'estado', t.estado, 'erro', t.erro_resumo,
            'caminho', t.caminho_venda, 'motivo_modelo', t.motivo_modelo_venda,
            'resumido', t.texto_resumido_venda, 'entrega', e.estado, 'erro_entrega', e.erro_codigo,
            'data', t.criado_em,
            'texto', CASE WHEN c.versao IN ((t.mensagem_payload->>'versao')::TIMESTAMPTZ,
                CASE WHEN t.estado = 'ENVIADA' THEN t.finalizado_em END)
                THEN t.mensagem_payload->>'texto' END
        ) AS tentativa
        FROM public.envios_whatsapp_pedidos p
        JOIN public.envios_whatsapp_tentativas t ON t.pedido_id = p.id AND t.empresa_id = p.empresa_id
        LEFT JOIN public.envios_whatsapp_entregas e ON e.tentativa_id = t.id AND e.empresa_id = t.empresa_id
        WHERE p.empresa_id = p_empresa AND p.orcamento_insumos_id = p_venda
        ORDER BY p.id DESC, t.numero DESC
        LIMIT 1
    ) ultima ON TRUE;
$$;

-- Serializa cliques da mesma venda. A tentativa vista confirma um reenvio explícito e
-- impede duplicata por recarga, clique simultâneo ou perda da resposta do IPC.
CREATE OR REPLACE FUNCTION public.solicitar_whatsapp_venda(
    p_empresa INTEGER, p_venda INTEGER, p_perfil INTEGER, p_versao TIMESTAMPTZ,
    p_texto TEXT, p_tentativa_vista BIGINT, p_confirmar_incerta BOOLEAN
)
RETURNS JSONB
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_contexto RECORD;
    v_ultima RECORD;
    v_pedido BIGINT;
    v_tentativa BIGINT;
BEGIN
    PERFORM 1 FROM public.orcamentos_insumos WHERE id = p_venda AND empresa_id = p_empresa FOR UPDATE;
    IF NOT FOUND THEN
        RETURN jsonb_build_object('erro', 'Orçamento não encontrado nesta empresa.');
    END IF;
    SELECT * INTO v_contexto FROM public.whatsapp_venda_contexto(p_empresa, p_venda);
    IF p_versao IS DISTINCT FROM v_contexto.versao THEN
        RETURN jsonb_build_object('erro', 'O orçamento foi alterado. Reabra o envio para revisar a versão atual.');
    END IF;
    IF v_contexto.motivo IS NOT NULL THEN
        RETURN jsonb_build_object('erro', v_contexto.motivo);
    END IF;
    IF p_texto IS NULL OR p_texto !~ '[^[:space:]]' OR char_length(p_texto) > 4096 THEN
        RETURN jsonb_build_object('erro', 'Escreva uma mensagem com até 4096 caracteres.');
    END IF;
    SELECT t.id, t.estado INTO v_ultima
    FROM public.envios_whatsapp_pedidos p
    JOIN public.envios_whatsapp_tentativas t ON t.pedido_id = p.id AND t.empresa_id = p.empresa_id
    WHERE p.empresa_id = p_empresa AND p.orcamento_insumos_id = p_venda
    ORDER BY p.id DESC, t.numero DESC LIMIT 1;

    IF v_ultima.estado IN ('PENDENTE', 'PREPARANDO') OR v_ultima.id IS DISTINCT FROM p_tentativa_vista THEN
        RETURN jsonb_build_object('erro', 'Já existe outro pedido de WhatsApp para este orçamento. Confira o resultado.');
    END IF;
    IF v_ultima.estado = 'INCERTA' AND p_confirmar_incerta IS DISTINCT FROM TRUE THEN
        RETURN jsonb_build_object('erro', 'Confirme o reenvio. A mensagem anterior pode ter sido enviada.');
    END IF;

    INSERT INTO public.envios_whatsapp_pedidos
        (empresa_id, orcamento_insumos_id, tipo, chave_evento, criado_por_profile_id)
    VALUES (p_empresa, p_venda, 'orcamento_venda', 'i:' || gen_random_uuid(), p_perfil)
    RETURNING id INTO v_pedido;
    INSERT INTO public.envios_whatsapp_tentativas
        (empresa_id, pedido_id, numero, origem, estado, provedor, mensagem_payload, criado_por_profile_id)
    VALUES (p_empresa, v_pedido, 1, CASE WHEN v_ultima.id IS NULL THEN 'AUTOMATICO' ELSE 'REENVIO_MANUAL' END,
        'PENDENTE', 'CENTRAL', jsonb_build_object(
            'contato', v_contexto.telefone, 'versao', v_contexto.versao,
            'phoneNumberId', v_contexto.phone_number_id, 'texto', p_texto,
            'statusAnterior', v_contexto.status
        ), p_perfil)
    RETURNING id INTO v_tentativa;
    RETURN jsonb_build_object('id', v_tentativa);
END;
$$;

-- A reserva existente continua com a mesma assinatura. A venda tem sua própria validação
-- na hora de enviar, vinculada à instância que reservou a tentativa.
CREATE OR REPLACE FUNCTION public.preparar_whatsapp_venda(
    p_tentativa BIGINT, p_instancia TEXT, p_janela_recusada BOOLEAN
)
RETURNS JSONB
LANGUAGE plpgsql VOLATILE SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_t RECORD;
    v_contexto RECORD;
    v_caminho TEXT;
    v_motivo TEXT;
BEGIN
    SELECT t.empresa_id, t.mensagem_payload, t.caminho_venda, p.orcamento_insumos_id INTO v_t
    FROM public.envios_whatsapp_tentativas t
    JOIN public.envios_whatsapp_pedidos p ON p.id = t.pedido_id AND p.empresa_id = t.empresa_id
    WHERE t.id = p_tentativa AND t.estado = 'PREPARANDO' AND t.reservado_por = p_instancia
      AND p.tipo = 'orcamento_venda' FOR UPDATE OF t;
    IF NOT FOUND THEN
        RETURN jsonb_build_object('erro', 'A reserva do envio não está mais ativa.');
    END IF;
    SELECT * INTO v_contexto FROM public.whatsapp_venda_contexto(v_t.empresa_id, v_t.orcamento_insumos_id);
    IF v_contexto.versao IS NULL OR v_contexto.versao IS DISTINCT FROM (v_t.mensagem_payload->>'versao')::TIMESTAMPTZ THEN
        RETURN jsonb_build_object('erro', 'O orçamento foi alterado antes do envio.');
    END IF;
    IF v_contexto.motivo IS NOT NULL THEN
        RETURN jsonb_build_object('erro', v_contexto.motivo);
    END IF;
    IF v_contexto.telefone IS DISTINCT FROM v_t.mensagem_payload->>'contato'
       OR v_contexto.phone_number_id IS DISTINCT FROM v_t.mensagem_payload->>'phoneNumberId' THEN
        RETURN jsonb_build_object('erro', 'O telefone do destinatário ou o número da empresa mudou. Revise o envio.');
    END IF;
    IF p_janela_recusada THEN
        IF v_t.caminho_venda IS DISTINCT FROM 'LIVRE' THEN
            RETURN jsonb_build_object('erro', 'A tentativa de envio direto não está ativa.');
        END IF;
        v_motivo := 'META_131047';
    ELSIF COALESCE((v_t.mensagem_payload->>'forcarModelo')::BOOLEAN, FALSE) THEN
        -- Nova tentativa criada pela recusa assíncrona (131047) da mensagem direta.
        v_motivo := 'META_131047';
    ELSIF v_contexto.janela_ate IS NULL OR v_contexto.janela_ate <= statement_timestamp() THEN
        v_motivo := 'JANELA_FECHADA';
    END IF;
    v_caminho := CASE WHEN v_motivo IS NULL THEN 'LIVRE' ELSE 'MODELO' END;
    UPDATE public.envios_whatsapp_tentativas SET caminho_venda = v_caminho, motivo_modelo_venda = v_motivo
    WHERE id = p_tentativa;

    RETURN jsonb_build_object(
        'caminho', v_caminho, 'motivo', v_motivo,
        'telefone', v_contexto.telefone, 'phone_number_id', v_contexto.phone_number_id,
        'texto', v_t.mensagem_payload->>'texto', 'nome', v_contexto.nome, 'numero', v_contexto.numero
    );
END;
$$;

CREATE OR REPLACE FUNCTION autoos_proteger_envio_whatsapp()
RETURNS TRIGGER
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        IF pg_trigger_depth() <= 1 THEN
            RAISE EXCEPTION 'O histórico de envios de WhatsApp não pode ser apagado';
        END IF;
        RETURN OLD;
    END IF;

    IF TG_TABLE_NAME = 'envios_whatsapp_pedidos' THEN
        RAISE EXCEPTION 'Pedido de envio é imutável';
    END IF;

    IF NEW.pedido_id IS DISTINCT FROM OLD.pedido_id
       OR NEW.empresa_id IS DISTINCT FROM OLD.empresa_id
       OR NEW.numero IS DISTINCT FROM OLD.numero
       OR NEW.origem IS DISTINCT FROM OLD.origem
       OR NEW.provedor IS DISTINCT FROM OLD.provedor
       OR NEW.criado_em IS DISTINCT FROM OLD.criado_em
       OR NEW.mensagem_payload IS DISTINCT FROM OLD.mensagem_payload
       OR (OLD.estado NOT IN ('PENDENTE', 'PREPARANDO') AND (
            NEW.estado IS DISTINCT FROM OLD.estado
            OR NEW.finalizado_em IS DISTINCT FROM OLD.finalizado_em
            OR NEW.mensagem_externa_id IS DISTINCT FROM OLD.mensagem_externa_id
            OR NEW.erro_resumo IS DISTINCT FROM OLD.erro_resumo
            OR NEW.destino_final IS DISTINCT FROM OLD.destino_final
            OR NEW.reservado_em IS DISTINCT FROM OLD.reservado_em
            OR NEW.reservado_por IS DISTINCT FROM OLD.reservado_por
            OR NEW.provedor_usado IS DISTINCT FROM OLD.provedor_usado
            OR NEW.caminho_venda IS DISTINCT FROM OLD.caminho_venda
            OR NEW.motivo_modelo_venda IS DISTINCT FROM OLD.motivo_modelo_venda
            OR NEW.texto_resumido_venda IS DISTINCT FROM OLD.texto_resumido_venda)) THEN
        RAISE EXCEPTION 'Tentativa de envio é imutável depois de concluída';
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION autoos_registrar_historico_envio(
    p_tentativa_id BIGINT,
    p_enviado BOOLEAN,
    p_erro TEXT
)
RETURNS VOID
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_t RECORD;
    v_payload JSONB;
BEGIN
    SELECT t.empresa_id, t.mensagem_payload, p.equipamento_id, p.orcamento_insumos_id, t.criado_por_profile_id,
           t.finalizado_em INTO v_t
    FROM public.envios_whatsapp_tentativas t
    JOIN public.envios_whatsapp_pedidos p ON p.id = t.pedido_id AND p.empresa_id = t.empresa_id
    WHERE t.id = p_tentativa_id;
    IF NOT FOUND OR v_t.mensagem_payload IS NULL THEN
        RETURN;
    END IF;
    v_payload := v_t.mensagem_payload;

    IF v_t.orcamento_insumos_id IS NOT NULL THEN
        -- Um aceite só marca a versão congelada. Uma edição ou decisão durante a chamada
        -- externa não pode ser sobrescrita. O resultado da tentativa ainda fica registrado.
        IF p_enviado THEN
            UPDATE public.orcamentos_insumos
            SET status = 'ENVIADO', enviado_em = statement_timestamp(), atualizado_em = statement_timestamp()
            WHERE id = v_t.orcamento_insumos_id AND empresa_id = v_t.empresa_id
              AND status IN ('RASCUNHO', 'ENVIADO')
              AND atualizado_em = (v_payload->>'versao')::TIMESTAMPTZ;
            IF FOUND THEN
                -- O status `failed` 131047 pode ter chegado antes do `wamid` e sido aplicado pelo
                -- gatilho da 0069 no UPDATE da tentativa, antes desta marcação: a queda para o
                -- modelo não achou o orçamento ENVIADO. Reconcilia agora, na mesma transação.
                IF EXISTS (
                    SELECT 1 FROM public.envios_whatsapp_entregas e
                    WHERE e.tentativa_id = p_tentativa_id AND e.empresa_id = v_t.empresa_id
                      AND e.estado = 'FALHOU' AND e.erro_codigo = '131047'
                ) THEN
                    PERFORM public.autoos_whatsapp_venda_cair_para_modelo(p_tentativa_id, v_t.empresa_id);
                END IF;
                -- Registra SENT só se a reconciliação não tiver desfeito a marcação desta tentativa.
                IF EXISTS (
                    SELECT 1 FROM public.orcamentos_insumos o
                    WHERE o.id = v_t.orcamento_insumos_id AND o.empresa_id = v_t.empresa_id
                      AND o.status = 'ENVIADO' AND o.atualizado_em = v_t.finalizado_em
                ) THEN
                    INSERT INTO public.security_audit_log (empresa_id, event_type, profile_id, profile_name, details, success)
                    VALUES (v_t.empresa_id, 'INSUMOS_QUOTE_SENT', v_t.criado_por_profile_id,
                        (SELECT nome FROM public.security_profiles WHERE id = v_t.criado_por_profile_id),
                        format('orcamento_id=%s; canal=WHATSAPP; tentativa=%s', v_t.orcamento_insumos_id, p_tentativa_id), TRUE);
                END IF;
            END IF;
        END IF;
        RETURN;
    END IF;

    INSERT INTO public.comunicacoes
        (empresa_id, equipamento_id, tipo, canal, destinatario, contato, mensagem, enviado, data_envio, erro)
    VALUES
        (v_t.empresa_id, v_t.equipamento_id,
         COALESCE(NULLIF(v_payload->>'tipoComunicacao', ''), 'ORCAMENTO'), 'WHATSAPP',
         COALESCE(NULLIF(btrim(v_payload->>'destinatario'), ''), 'Cliente'),
         COALESCE(NULLIF(v_payload->>'contato', ''), '-'),
         COALESCE(NULLIF(v_payload->>'historico', ''), 'Envio de WhatsApp.'),
         p_enviado, CASE WHEN p_enviado THEN statement_timestamp() END, left(p_erro, 300));
END;
$$;

-- A conclusão e o registro de truncamento compartilham a mesma transação.
CREATE OR REPLACE FUNCTION public.concluir_whatsapp_venda(
    p_tentativa_id BIGINT, p_instancia TEXT, p_estado TEXT, p_provedor TEXT,
    p_mensagem_externa_id TEXT, p_erro TEXT, p_resumido BOOLEAN
)
RETURNS BOOLEAN
LANGUAGE plpgsql VOLATILE SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
BEGIN
    UPDATE public.envios_whatsapp_tentativas t SET texto_resumido_venda = p_resumido
    FROM public.envios_whatsapp_pedidos p
    WHERE t.id = p_tentativa_id AND t.estado = 'PREPARANDO' AND t.reservado_por = p_instancia
      AND p.id = t.pedido_id AND p.empresa_id = t.empresa_id AND p.tipo = 'orcamento_venda';
    IF NOT FOUND THEN
        RETURN FALSE;
    END IF;
    RETURN public.concluir_envio_whatsapp(p_tentativa_id, p_instancia, p_estado, p_provedor, p_mensagem_externa_id, p_erro);
END;
$$;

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
               WHEN p.tipo = 'orcamento_venda' THEN TRUE -- Revalidada por preparar_whatsapp_venda.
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

CREATE OR REPLACE FUNCTION public.whatsapp_webhook_registrar_mensagem(
    p_phone_number_id TEXT,
    p_wamid TEXT,
    p_de TEXT,
    p_nome_perfil TEXT,
    p_contexto_wamid TEXT,
    p_texto TEXT,
    p_momento TIMESTAMPTZ
)
RETURNS TABLE (resultado TEXT, equipamento_id INTEGER)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_empresas INTEGER[];
    v_de TEXT := regexp_replace(COALESCE(p_de, ''), '[^0-9]', '', 'g');
    v_chave_tel TEXT;
    v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento, statement_timestamp()), statement_timestamp());
    v_texto TEXT := NULLIF(left(btrim(COALESCE(p_texto, '')), 4000), '');
    v_nome TEXT := NULLIF(left(btrim(regexp_replace(COALESCE(p_nome_perfil, ''), '[[:cntrl:]]', ' ', 'g')), 80), '');
    v_alvos TEXT[];
    v_empresa INTEGER;
    v_equipamento INTEGER;
    v_resultado TEXT;
    v_evento BIGINT;
    v_eq RECORD;
    v_trecho TEXT;
    v_venda TEXT;
BEGIN
    v_empresas := public.autoos_whatsapp_empresas_do_numero(p_phone_number_id);
    IF cardinality(v_empresas) = 0 THEN
        RETURN QUERY SELECT 'NUMERO_DESCONHECIDO'::TEXT, NULL::INTEGER;
        RETURN;
    END IF;
    IF p_wamid IS NULL OR char_length(btrim(p_wamid)) NOT BETWEEN 1 AND 200
       OR char_length(v_de) NOT BETWEEN 8 AND 20 THEN
        RETURN QUERY SELECT 'INVALIDA'::TEXT, NULL::INTEGER;
        RETURN;
    END IF;
    v_chave_tel := public.autoos_whatsapp_chave_telefone(v_de);

    -- Mesmo sem OS, o horário da mensagem recebida abre a janela. Reentregas e eventos
    -- fora de ordem nunca prorrogam a janela. Sem timestamp válido a janela fica fechada.
    IF p_momento IS NOT NULL AND p_momento <= statement_timestamp()
       AND p_momento > statement_timestamp() - interval '24 hours' THEN
        INSERT INTO public.whatsapp_ultima_entrada (empresa_id, phone_number_id, telefone, ultima_mensagem_em)
        SELECT unnest(v_empresas), btrim(p_phone_number_id), v_chave_tel, p_momento
        ON CONFLICT (empresa_id, phone_number_id, telefone) DO UPDATE
        SET ultima_mensagem_em = EXCLUDED.ultima_mensagem_em
        WHERE whatsapp_ultima_entrada.ultima_mensagem_em < EXCLUDED.ultima_mensagem_em;
    END IF;

    IF p_texto IS NULL THEN
        RETURN QUERY SELECT 'JANELA_REGISTRADA'::TEXT, NULL::INTEGER;
        RETURN;
    END IF;

    -- Uma resposta que cita um orçamento de venda não cai no cruzamento de telefone com uma OS:
    -- o aviso da equipe aponta o orçamento citado.
    SELECT t.empresa_id, 'OI-' || o.numero INTO v_empresa, v_venda
    FROM public.envios_whatsapp_tentativas t
    JOIN public.envios_whatsapp_pedidos p ON p.id = t.pedido_id AND p.empresa_id = t.empresa_id
    JOIN public.orcamentos_insumos o ON o.id = p.orcamento_insumos_id AND o.empresa_id = p.empresa_id
    WHERE p_contexto_wamid IS NOT NULL AND t.mensagem_externa_id = btrim(p_contexto_wamid)
      AND t.empresa_id = ANY (v_empresas) AND t.provedor_usado = 'CLOUD_API'
      AND t.mensagem_payload->>'phoneNumberId' = btrim(p_phone_number_id)
    ORDER BY t.id DESC LIMIT 1;
    IF v_venda IS NOT NULL THEN
        v_resultado := 'SEM_OS';
    END IF;

    -- 1. Mensagem citada.
    IF v_resultado IS NULL AND p_contexto_wamid IS NOT NULL AND btrim(p_contexto_wamid) <> '' THEN
        SELECT array_agg(DISTINCT t.empresa_id || ':' || p.equipamento_id) INTO v_alvos
        FROM public.envios_whatsapp_tentativas t
        JOIN public.envios_whatsapp_pedidos p ON p.id = t.pedido_id AND p.empresa_id = t.empresa_id
        WHERE t.mensagem_externa_id = btrim(p_contexto_wamid)
          AND t.empresa_id = ANY (v_empresas)
          AND t.provedor_usado = 'CLOUD_API' AND p.equipamento_id IS NOT NULL;
        IF cardinality(v_alvos) = 1 THEN
            v_empresa := split_part(v_alvos[1], ':', 1)::INTEGER;
            v_equipamento := split_part(v_alvos[1], ':', 2)::INTEGER;
            v_resultado := 'LIGADA_CONTEXTO';
        END IF;
    END IF;

    -- 2. Telefone, só com uma OS candidata.
    IF v_equipamento IS NULL AND v_resultado IS NULL THEN
        SELECT array_agg(DISTINCT c.alvo) INTO v_alvos
        FROM (
            SELECT t.empresa_id || ':' || p.equipamento_id AS alvo
            FROM public.envios_whatsapp_tentativas t
            JOIN public.envios_whatsapp_pedidos p ON p.id = t.pedido_id AND p.empresa_id = t.empresa_id
            JOIN public.equipamentos e ON e.id = p.equipamento_id AND e.empresa_id = p.empresa_id
            WHERE t.empresa_id = ANY (v_empresas)
              AND t.estado = 'ENVIADA'
              AND e.status = 'AGUARDANDO_APROVACAO'
              AND public.autoos_whatsapp_chave_telefone(t.mensagem_payload->>'contato') = v_chave_tel
            UNION
            SELECT e.empresa_id || ':' || e.id
            FROM public.equipamentos e
            WHERE e.empresa_id = ANY (v_empresas)
              AND e.status = 'AGUARDANDO_APROVACAO'
              AND public.autoos_whatsapp_chave_telefone(e.cliente_telefone) = v_chave_tel
            UNION
            SELECT e.empresa_id || ':' || e.id
            FROM public.equipamentos e
            JOIN public.cliente_contatos cc ON cc.cliente_id = e.cliente_id AND cc.empresa_id = e.empresa_id
            WHERE e.empresa_id = ANY (v_empresas)
              AND e.status = 'AGUARDANDO_APROVACAO'
              AND cc.ativo
              AND public.autoos_whatsapp_chave_telefone(cc.telefone) = v_chave_tel
        ) c;
        IF cardinality(v_alvos) = 1 THEN
            v_empresa := split_part(v_alvos[1], ':', 1)::INTEGER;
            v_equipamento := split_part(v_alvos[1], ':', 2)::INTEGER;
            v_resultado := 'LIGADA_TELEFONE';
        ELSIF cardinality(v_alvos) > 1 THEN
            v_resultado := 'AMBIGUA';
        ELSE
            v_resultado := 'SEM_OS';
        END IF;
    END IF;

    IF v_empresa IS NULL THEN
        IF cardinality(v_empresas) <> 1 THEN
            RETURN QUERY SELECT 'IGNORADA'::TEXT, NULL::INTEGER;
            RETURN;
        END IF;
        v_empresa := v_empresas[1];
    END IF;

    INSERT INTO public.whatsapp_webhook_eventos
        (empresa_id, chave, tipo, resultado, equipamento_id, telefone_mascarado)
    VALUES
        (v_empresa, 'm:' || btrim(p_wamid), 'MENSAGEM', v_resultado, v_equipamento, public.autoos_whatsapp_mascarar(v_de))
    ON CONFLICT (chave) DO NOTHING
    RETURNING id INTO v_evento;
    IF v_evento IS NULL THEN
        RETURN QUERY SELECT 'DUPLICADO'::TEXT, NULL::INTEGER;
        RETURN;
    END IF;

    v_trecho := CASE WHEN v_texto IS NULL THEN '(mensagem sem texto)'
                     WHEN char_length(v_texto) > 280 THEN '“' || left(v_texto, 279) || '…”'
                     ELSE '“' || v_texto || '”' END;

    IF v_equipamento IS NOT NULL THEN
        SELECT e.id, e.marca, e.modelo, e.cliente_nome INTO v_eq
        FROM public.equipamentos e WHERE e.id = v_equipamento AND e.empresa_id = v_empresa;

        -- Histórico visível na OS. `enviado` = registrado com sucesso (a tela não mostra "falhou").
        INSERT INTO public.comunicacoes
            (empresa_id, equipamento_id, tipo, canal, destinatario, contato, assunto, mensagem, enviado, data_envio)
        VALUES
            (v_empresa, v_equipamento, 'RESPOSTA_CLIENTE', 'WHATSAPP',
             COALESCE(v_nome, NULLIF(btrim(v_eq.cliente_nome), ''), 'Cliente'),
             v_de, 'Resposta do cliente pelo WhatsApp',
             COALESCE(v_texto, '(mensagem sem texto)'), TRUE, v_momento);

        INSERT INTO public.portal_alertas (empresa_id, equipamento_id, tipo, titulo, detalhe)
        VALUES
            (v_empresa, v_equipamento, 'WHATSAPP_RECEBIDO',
             left('Resposta no WhatsApp: OS #' || v_equipamento || ' · '
                  || btrim(COALESCE(v_eq.marca, '') || ' ' || COALESCE(v_eq.modelo, '')), 200),
             left(COALESCE(NULLIF(btrim(v_eq.cliente_nome), ''), v_nome, 'Cliente') || ': ' || v_trecho, 600));
    ELSIF v_venda IS NOT NULL THEN
        INSERT INTO public.portal_alertas (empresa_id, equipamento_id, tipo, titulo, detalhe)
        VALUES
            (v_empresa, NULL, 'WHATSAPP_RECEBIDO',
             left('Resposta no WhatsApp: orçamento ' || v_venda, 200),
             left('De: +' || public.autoos_whatsapp_mascarar(v_de) || COALESCE(' (' || v_nome || ')', '') || ' · ' || v_trecho, 600));
    ELSE
        INSERT INTO public.portal_alertas (empresa_id, equipamento_id, tipo, titulo, detalhe)
        VALUES
            (v_empresa, NULL, 'WHATSAPP_RECEBIDO',
             'Mensagem no WhatsApp sem OS identificada',
             left('De: +' || public.autoos_whatsapp_mascarar(v_de) || COALESCE(' (' || v_nome || ')', '')
                  || CASE WHEN v_resultado = 'AMBIGUA' THEN ' · mais de uma OS aguardando aprovação para este número' ELSE '' END
                  || ' · ' || v_trecho, 600));
    END IF;

    RETURN QUERY SELECT v_resultado, v_equipamento;
END;
$$;

CREATE OR REPLACE FUNCTION public.avisar_whatsapp_venda()
RETURNS TRIGGER
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_id BIGINT;
    v_venda INTEGER;
BEGIN
    IF TG_TABLE_NAME = 'envios_whatsapp_tentativas' THEN
        v_id := NEW.id;
    ELSIF TG_TABLE_NAME = 'envios_whatsapp_entregas' THEN
        v_id := NEW.tentativa_id;
    END IF;
    IF v_id IS NOT NULL THEN
        SELECT p.orcamento_insumos_id INTO v_venda
        FROM public.envios_whatsapp_tentativas t
        JOIN public.envios_whatsapp_pedidos p ON p.id = t.pedido_id AND p.empresa_id = t.empresa_id
        WHERE t.id = v_id AND t.empresa_id = NEW.empresa_id;
    END IF;
    IF v_venda IS NOT NULL OR TG_TABLE_NAME = 'whatsapp_ultima_entrada' THEN
        PERFORM pg_notify('autoos_mudancas', json_build_object(
            'e', NEW.empresa_id, 't', TG_TABLE_NAME, 'id', v_id, 'ref', v_venda, 'op', left(TG_OP, 1)
        )::TEXT);
    END IF;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS trg_avisar_whatsapp_venda ON envios_whatsapp_tentativas;
CREATE TRIGGER trg_avisar_whatsapp_venda AFTER INSERT OR UPDATE OF estado ON envios_whatsapp_tentativas
    FOR EACH ROW EXECUTE FUNCTION public.avisar_whatsapp_venda();
DROP TRIGGER IF EXISTS trg_avisar_whatsapp_venda ON envios_whatsapp_entregas;
CREATE TRIGGER trg_avisar_whatsapp_venda AFTER INSERT OR UPDATE OF estado ON envios_whatsapp_entregas
    FOR EACH ROW EXECUTE FUNCTION public.avisar_whatsapp_venda();
DROP TRIGGER IF EXISTS trg_avisar_whatsapp_venda ON whatsapp_ultima_entrada;
CREATE TRIGGER trg_avisar_whatsapp_venda AFTER INSERT OR UPDATE ON whatsapp_ultima_entrada
    FOR EACH ROW EXECUTE FUNCTION public.avisar_whatsapp_venda();

-- A Meta costuma recusar a mensagem direta fora da janela de forma assíncrona: aceita o envio
-- (a tentativa fica ENVIADA e o orçamento é marcado) e depois manda o status `failed` com o
-- código 131047. Nesse caso, uma única vez por pedido, o orçamento volta ao status anterior ao
-- envio e uma nova tentativa entra na fila forçando o modelo (`forcarModelo`). Se o orçamento
-- mudou depois do envio (edição, decisão), nada é refeito: a tela mostra a falha e o WhatsApp manual.
-- A queda tem dois pontos de entrada, porque o status pode chegar antes ou depois do `wamid`:
-- o gatilho abaixo (status depois da conclusão) e `autoos_registrar_historico_envio` (status
-- guardado em `whatsapp_status_pendentes` e aplicado antes de o orçamento ser marcado ENVIADO).
-- A função é idempotente: a trava do pedido e a regra "uma vez por pedido" impedem segunda queda.
CREATE OR REPLACE FUNCTION public.autoos_whatsapp_venda_cair_para_modelo(p_tentativa BIGINT, p_empresa INTEGER)
RETURNS VOID
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_t RECORD;
    v_versao TIMESTAMPTZ;
BEGIN
    SELECT t.id, t.pedido_id, t.numero, t.empresa_id, t.finalizado_em, t.mensagem_payload,
           t.criado_por_profile_id, p.orcamento_insumos_id
    INTO v_t
    FROM public.envios_whatsapp_tentativas t
    JOIN public.envios_whatsapp_pedidos p ON p.id = t.pedido_id AND p.empresa_id = t.empresa_id
    WHERE t.id = p_tentativa AND t.empresa_id = p_empresa
      AND p.tipo = 'orcamento_venda' AND t.estado = 'ENVIADA' AND t.caminho_venda = 'LIVRE'
    FOR UPDATE OF p;
    IF NOT FOUND THEN
        RETURN;
    END IF;
    -- Uma vez por pedido: a tentativa recusada precisa ser a última e nenhuma pode ter forçado o modelo.
    IF EXISTS (
        SELECT 1 FROM public.envios_whatsapp_tentativas t
        WHERE t.pedido_id = v_t.pedido_id
          AND (t.numero > v_t.numero OR COALESCE((t.mensagem_payload->>'forcarModelo')::BOOLEAN, FALSE))
    ) THEN
        RETURN;
    END IF;

    -- Só desfaz a marcação feita por este envio (mesmo instante da conclusão, nada mudou depois).
    -- `clock_timestamp()`: na corrida a queda roda no mesmo comando da conclusão, e a versão
    -- reaberta precisa ser diferente da versão marcada como enviada.
    UPDATE public.orcamentos_insumos
    SET status = CASE WHEN v_t.mensagem_payload->>'statusAnterior' = 'RASCUNHO' THEN 'RASCUNHO' ELSE status END,
        atualizado_em = GREATEST(clock_timestamp(), statement_timestamp() + INTERVAL '1 microsecond')
    WHERE id = v_t.orcamento_insumos_id AND empresa_id = v_t.empresa_id
      AND status = 'ENVIADO' AND atualizado_em = v_t.finalizado_em
    RETURNING atualizado_em INTO v_versao;
    IF v_versao IS NULL THEN
        RETURN;
    END IF;

    INSERT INTO public.envios_whatsapp_tentativas
        (empresa_id, pedido_id, numero, origem, estado, provedor, mensagem_payload, criado_por_profile_id)
    VALUES (v_t.empresa_id, v_t.pedido_id, v_t.numero + 1, 'AUTOMATICO', 'PENDENTE', 'CENTRAL',
        v_t.mensagem_payload || jsonb_build_object('versao', v_versao, 'forcarModelo', TRUE),
        v_t.criado_por_profile_id);
    INSERT INTO public.security_audit_log (empresa_id, event_type, profile_id, profile_name, details, success)
    VALUES (v_t.empresa_id, 'INSUMOS_QUOTE_WHATSAPP_TEMPLATE_FALLBACK', v_t.criado_por_profile_id,
        (SELECT nome FROM public.security_profiles WHERE id = v_t.criado_por_profile_id),
        format('orcamento_id=%s; tentativa_recusada=%s; codigo=131047', v_t.orcamento_insumos_id, v_t.id), TRUE);
END;
$$;

CREATE OR REPLACE FUNCTION public.autoos_whatsapp_venda_recusa_janela()
RETURNS TRIGGER
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
BEGIN
    IF NEW.estado <> 'FALHOU' OR NEW.erro_codigo IS DISTINCT FROM '131047'
       OR (TG_OP = 'UPDATE' AND OLD.estado = 'FALHOU') THEN
        RETURN NULL;
    END IF;
    PERFORM public.autoos_whatsapp_venda_cair_para_modelo(NEW.tentativa_id, NEW.empresa_id);
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS trg_whatsapp_venda_recusa_janela ON envios_whatsapp_entregas;
CREATE TRIGGER trg_whatsapp_venda_recusa_janela AFTER INSERT OR UPDATE OF estado ON envios_whatsapp_entregas
    FOR EACH ROW EXECUTE FUNCTION public.autoos_whatsapp_venda_recusa_janela();

DO $$
DECLARE
    v_role TEXT;
    v_funcao TEXT;
BEGIN
    FOREACH v_funcao IN ARRAY ARRAY[
        'whatsapp_venda_contexto(INTEGER, INTEGER)', 'whatsapp_venda_status(INTEGER, INTEGER)',
        'solicitar_whatsapp_venda(INTEGER, INTEGER, INTEGER, TIMESTAMPTZ, TEXT, BIGINT, BOOLEAN)',
        'preparar_whatsapp_venda(BIGINT, TEXT, BOOLEAN)',
        'concluir_whatsapp_venda(BIGINT, TEXT, TEXT, TEXT, TEXT, TEXT, BOOLEAN)',
        'avisar_whatsapp_venda()', 'autoos_whatsapp_venda_recusa_janela()',
        'autoos_whatsapp_venda_cair_para_modelo(BIGINT, INTEGER)'
    ] LOOP
        EXECUTE format('REVOKE ALL ON FUNCTION public.%s FROM PUBLIC', v_funcao);
        FOREACH v_role IN ARRAY ARRAY['anon', 'authenticated', 'service_role'] LOOP
            IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = v_role) THEN
                EXECUTE format('REVOKE ALL ON FUNCTION public.%s FROM %I', v_funcao, v_role);
            END IF;
        END LOOP;
    END LOOP;
    FOREACH v_role IN ARRAY ARRAY['anon', 'authenticated', 'service_role'] LOOP
        IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = v_role) THEN
            EXECUTE format('REVOKE ALL ON TABLE public.whatsapp_ultima_entrada FROM %I', v_role);
        END IF;
    END LOOP;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role') THEN
        GRANT EXECUTE ON FUNCTION public.preparar_whatsapp_venda(BIGINT, TEXT, BOOLEAN) TO service_role;
        GRANT EXECUTE ON FUNCTION public.concluir_whatsapp_venda(BIGINT, TEXT, TEXT, TEXT, TEXT, TEXT, BOOLEAN) TO service_role;
    END IF;
END;
$$;
