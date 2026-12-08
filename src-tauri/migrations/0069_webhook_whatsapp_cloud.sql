-- 0069: webhook do WhatsApp Cloud API para o número do envio central (Edge Function `whatsapp-webhook`).
--
-- O webhook faz duas coisas:
--   * statuses[]: registra a entrega (enviada → entregue → lida, ou falhou) das mensagens que o
--     processador central enviou. A tentativa (0033/0034) é imutável depois de concluída, então a
--     entrega fica numa tabela própria, que só avança.
--   * messages[]: liga a resposta do cliente à OS (pela mensagem citada ou, sem ambiguidade, pelo
--     telefone), grava em `comunicacoes` e avisa a equipe pelo sino (`portal_alertas`).
-- Nunca altera senha, nunca registra aprovação/recusa e nunca responde ao cliente.
--
-- A rota é pelo `phone_number_id` do número configurado em `envio_whatsapp_config_empresa`
-- (provedor CLOUD_API). Número desconhecido é ignorado sem gravar nada.

-- ─── Deduplicação de eventos ────────────────────────────────────────────────
-- A Meta reenvia eventos. Cada evento com efeito grava a sua chave na mesma transação do efeito:
--   'm:<wamid>'            mensagem recebida
--   's:<wamid>:<status>'   status de uma mensagem enviada
CREATE TABLE IF NOT EXISTS whatsapp_webhook_eventos (
    id BIGSERIAL PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES empresas(id) ON DELETE CASCADE,
    chave TEXT NOT NULL,
    tipo TEXT NOT NULL,
    resultado TEXT NOT NULL,
    equipamento_id INTEGER,
    tentativa_id BIGINT,
    telefone_mascarado TEXT,
    recebido_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT uq_whatsapp_webhook_eventos_chave UNIQUE (chave),
    CONSTRAINT uq_whatsapp_webhook_eventos_id_empresa UNIQUE (id, empresa_id),
    CONSTRAINT chk_whatsapp_webhook_eventos_tipo CHECK (tipo IN ('MENSAGEM', 'STATUS')),
    CONSTRAINT chk_whatsapp_webhook_eventos_chave CHECK (char_length(chave) BETWEEN 3 AND 300),
    CONSTRAINT chk_whatsapp_webhook_eventos_resultado CHECK (char_length(resultado) BETWEEN 1 AND 40),
    CONSTRAINT fk_whatsapp_webhook_eventos_equipamento
        FOREIGN KEY (equipamento_id, empresa_id) REFERENCES equipamentos (id, empresa_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_whatsapp_webhook_eventos_empresa
    ON whatsapp_webhook_eventos (empresa_id, id DESC);

-- ─── Estado de entrega das tentativas enviadas ──────────────────────────────
DO $$
BEGIN
    ALTER TABLE envios_whatsapp_tentativas
        ADD CONSTRAINT uq_envios_whatsapp_tentativas_id_empresa UNIQUE (id, empresa_id);
EXCEPTION WHEN duplicate_object OR duplicate_table THEN NULL;
END;
$$;

-- O status chega pelo identificador que a Cloud API devolveu no envio (`mensagem_externa_id`).
CREATE INDEX IF NOT EXISTS idx_envios_whatsapp_tentativas_externa
    ON envios_whatsapp_tentativas (mensagem_externa_id)
    WHERE mensagem_externa_id IS NOT NULL;

-- Estados: ENVIADA (sent) < ENTREGUE (delivered) < LIDA (read). FALHOU (failed) só vale antes da
-- entrega e é final. Nunca regride.
CREATE TABLE IF NOT EXISTS envios_whatsapp_entregas (
    tentativa_id BIGINT PRIMARY KEY,
    empresa_id INTEGER NOT NULL,
    estado TEXT NOT NULL,
    enviada_em TIMESTAMPTZ,
    entregue_em TIMESTAMPTZ,
    lida_em TIMESTAMPTZ,
    falhou_em TIMESTAMPTZ,
    erro_codigo TEXT,
    erro_resumo TEXT,
    atualizado_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT chk_envios_whatsapp_entregas_estado CHECK (estado IN ('ENVIADA', 'ENTREGUE', 'LIDA', 'FALHOU')),
    CONSTRAINT chk_envios_whatsapp_entregas_erro_codigo CHECK (erro_codigo IS NULL OR erro_codigo ~ '^[0-9]{1,10}$'),
    CONSTRAINT chk_envios_whatsapp_entregas_erro CHECK (char_length(COALESCE(erro_resumo, '')) <= 300),
    CONSTRAINT fk_envios_whatsapp_entregas_tentativa
        FOREIGN KEY (tentativa_id, empresa_id)
        REFERENCES envios_whatsapp_tentativas (id, empresa_id)
        ON DELETE CASCADE
);

CREATE OR REPLACE FUNCTION public.autoos_ordem_entrega_whatsapp(p_estado TEXT)
RETURNS INTEGER
LANGUAGE sql IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT CASE p_estado WHEN 'ENVIADA' THEN 1 WHEN 'ENTREGUE' THEN 2 WHEN 'LIDA' THEN 3 WHEN 'FALHOU' THEN 4 ELSE 0 END
$$;

-- A entrega só avança; um momento já registrado não muda; FALHOU não sai e não vem depois da entrega.
CREATE OR REPLACE FUNCTION autoos_proteger_entrega_whatsapp()
RETURNS TRIGGER
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        IF pg_trigger_depth() <= 1 THEN
            RAISE EXCEPTION 'O histórico de entrega do WhatsApp não pode ser apagado';
        END IF;
        RETURN OLD;
    END IF;
    IF NEW.tentativa_id IS DISTINCT FROM OLD.tentativa_id
       OR NEW.empresa_id IS DISTINCT FROM OLD.empresa_id
       OR (OLD.estado = 'FALHOU' AND NEW IS DISTINCT FROM OLD)
       OR (NEW.estado = 'FALHOU' AND OLD.estado IN ('ENTREGUE', 'LIDA'))
       OR (NEW.estado <> 'FALHOU'
           AND public.autoos_ordem_entrega_whatsapp(NEW.estado) < public.autoos_ordem_entrega_whatsapp(OLD.estado))
       OR (OLD.enviada_em IS NOT NULL AND NEW.enviada_em IS DISTINCT FROM OLD.enviada_em)
       OR (OLD.entregue_em IS NOT NULL AND NEW.entregue_em IS DISTINCT FROM OLD.entregue_em)
       OR (OLD.lida_em IS NOT NULL AND NEW.lida_em IS DISTINCT FROM OLD.lida_em)
       OR (OLD.falhou_em IS NOT NULL AND NEW.falhou_em IS DISTINCT FROM OLD.falhou_em) THEN
        RAISE EXCEPTION 'A entrega do WhatsApp não pode regredir';
    END IF;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS trg_envios_whatsapp_entregas_avanca ON envios_whatsapp_entregas;
CREATE TRIGGER trg_envios_whatsapp_entregas_avanca
    BEFORE UPDATE OR DELETE ON envios_whatsapp_entregas
    FOR EACH ROW EXECUTE FUNCTION autoos_proteger_entrega_whatsapp();

-- ─── Alerta do sino para mensagem recebida ──────────────────────────────────
ALTER TABLE portal_alertas DROP CONSTRAINT IF EXISTS chk_portal_alertas_tipo;
ALTER TABLE portal_alertas ADD CONSTRAINT chk_portal_alertas_tipo CHECK (tipo IN (
    'RESPOSTA_RECEBIDA', 'RESPOSTA_ALTERADA', 'RESPOSTA_CANCELADA',
    'DECISAO_EFETIVADA', 'EFETIVACAO_FALHOU',
    'NEGOCIACAO_SOLICITADA', 'CORRECAO_SOLICITADA', 'DUVIDA_RECEBIDA',
    'CODIGO_NAO_ENTREGUE', 'WHATSAPP_RECEBIDO'
));

-- ─── Auxiliares ─────────────────────────────────────────────────────────────
-- Chave de comparação de telefone do Brasil: só dígitos, com DDI 55, sem o nono dígito do
-- celular (o `from` da Meta pode vir sem ele). Números de fora do Brasil ficam só com dígitos.
CREATE OR REPLACE FUNCTION public.autoos_whatsapp_chave_telefone(p_valor TEXT)
RETURNS TEXT
LANGUAGE plpgsql IMMUTABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v TEXT := regexp_replace(COALESCE(p_valor, ''), '[^0-9]', '', 'g');
BEGIN
    IF char_length(v) IN (10, 11) THEN
        v := '55' || v;
    END IF;
    IF char_length(v) = 13 AND left(v, 2) = '55' AND substr(v, 5, 1) = '9' THEN
        v := left(v, 4) || substr(v, 6);
    END IF;
    RETURN NULLIF(v, '');
END;
$$;

CREATE OR REPLACE FUNCTION public.autoos_whatsapp_mascarar(p_valor TEXT)
RETURNS TEXT
LANGUAGE sql IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT CASE WHEN char_length(v) > 8 THEN left(v, 4) || '****' || right(v, 4) ELSE '****' END
    FROM (SELECT regexp_replace(COALESCE(p_valor, ''), '[^0-9]', '', 'g') AS v) d
$$;

-- Empresas que usam este número da Cloud API.
CREATE OR REPLACE FUNCTION public.autoos_whatsapp_empresas_do_numero(p_phone_number_id TEXT)
RETURNS INTEGER[]
LANGUAGE sql STABLE
SET search_path = pg_catalog, public
AS $$
    SELECT COALESCE(array_agg(c.empresa_id ORDER BY c.empresa_id), ARRAY[]::INTEGER[])
    FROM public.envio_whatsapp_config_empresa c
    WHERE c.provedor = 'CLOUD_API'
      AND c.cloud_phone_number_id IS NOT NULL
      AND c.cloud_phone_number_id = btrim(COALESCE(p_phone_number_id, ''))
$$;

-- ─── Status de entrega ──────────────────────────────────────────────────────
-- Aplica um status a uma tentativa já identificada. É o único caminho que grava entrega: tanto o
-- webhook (status que chega com a tentativa já concluída) quanto a reaplicação de status que
-- chegaram antes do `wamid` (tabela `whatsapp_status_pendentes`) passam por aqui, então valem as
-- mesmas regras: deduplicação por 's:<wamid>:<status>' e nenhuma regressão.
-- Resultado: DUPLICADO, ATUALIZADO ou SEM_MUDANCA.
CREATE OR REPLACE FUNCTION public.autoos_whatsapp_aplicar_status(
    p_tentativa BIGINT,
    p_empresa INTEGER,
    p_wamid TEXT,
    p_status TEXT,
    p_momento TIMESTAMPTZ,
    p_erro_codigo TEXT,
    p_erro_resumo TEXT
)
RETURNS TEXT
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_novo TEXT := CASE lower(COALESCE(p_status, ''))
                       WHEN 'sent' THEN 'ENVIADA' WHEN 'delivered' THEN 'ENTREGUE'
                       WHEN 'read' THEN 'LIDA' WHEN 'failed' THEN 'FALHOU' END;
    v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento, statement_timestamp()), statement_timestamp());
    v_atual public.envios_whatsapp_entregas%ROWTYPE;
    v_estado TEXT;
    v_evento BIGINT;
    v_codigo TEXT := NULLIF(regexp_replace(COALESCE(p_erro_codigo, ''), '[^0-9]', '', 'g'), '');
    v_resumo TEXT := NULLIF(left(btrim(COALESCE(p_erro_resumo, '')), 300), '');
BEGIN
    IF v_novo IS NULL THEN
        RETURN 'SEM_MUDANCA';
    END IF;

    INSERT INTO public.whatsapp_webhook_eventos (empresa_id, chave, tipo, resultado, tentativa_id)
    VALUES (p_empresa, 's:' || btrim(p_wamid) || ':' || lower(p_status), 'STATUS', 'RECEBIDO', p_tentativa)
    ON CONFLICT (chave) DO NOTHING
    RETURNING id INTO v_evento;
    IF v_evento IS NULL THEN
        RETURN 'DUPLICADO';
    END IF;

    SELECT * INTO v_atual FROM public.envios_whatsapp_entregas WHERE tentativa_id = p_tentativa FOR UPDATE;
    IF NOT FOUND THEN
        INSERT INTO public.envios_whatsapp_entregas
            (tentativa_id, empresa_id, estado, enviada_em, entregue_em, lida_em, falhou_em, erro_codigo, erro_resumo)
        VALUES
            (p_tentativa, p_empresa, v_novo,
             CASE WHEN v_novo = 'ENVIADA' THEN v_momento END,
             CASE WHEN v_novo = 'ENTREGUE' THEN v_momento END,
             CASE WHEN v_novo = 'LIDA' THEN v_momento END,
             CASE WHEN v_novo = 'FALHOU' THEN v_momento END,
             CASE WHEN v_novo = 'FALHOU' THEN v_codigo END,
             CASE WHEN v_novo = 'FALHOU' THEN v_resumo END);
        UPDATE public.whatsapp_webhook_eventos SET resultado = 'ATUALIZADO' WHERE id = v_evento;
        RETURN 'ATUALIZADO';
    END IF;

    -- FALHOU é final; falha depois da entrega e estado anterior ao atual não mudam nada.
    IF v_atual.estado = 'FALHOU'
       OR (v_novo = 'FALHOU' AND v_atual.estado <> 'ENVIADA') THEN
        UPDATE public.whatsapp_webhook_eventos SET resultado = 'SEM_MUDANCA' WHERE id = v_evento;
        RETURN 'SEM_MUDANCA';
    END IF;

    v_estado := CASE
                    WHEN v_novo = 'FALHOU' THEN 'FALHOU'
                    WHEN public.autoos_ordem_entrega_whatsapp(v_novo) > public.autoos_ordem_entrega_whatsapp(v_atual.estado) THEN v_novo
                    ELSE v_atual.estado
                END;

    -- Eventos fora de ordem (read antes de delivered) ainda registram o momento que faltava.
    UPDATE public.envios_whatsapp_entregas
    SET estado = v_estado,
        enviada_em = COALESCE(enviada_em, CASE WHEN v_novo = 'ENVIADA' THEN v_momento END),
        entregue_em = COALESCE(entregue_em, CASE WHEN v_novo = 'ENTREGUE' THEN v_momento END),
        lida_em = COALESCE(lida_em, CASE WHEN v_novo = 'LIDA' THEN v_momento END),
        falhou_em = COALESCE(falhou_em, CASE WHEN v_novo = 'FALHOU' THEN v_momento END),
        erro_codigo = CASE WHEN v_novo = 'FALHOU' THEN v_codigo ELSE erro_codigo END,
        erro_resumo = CASE WHEN v_novo = 'FALHOU' THEN v_resumo ELSE erro_resumo END,
        atualizado_em = statement_timestamp()
    WHERE tentativa_id = p_tentativa;

    UPDATE public.whatsapp_webhook_eventos SET resultado = 'ATUALIZADO' WHERE id = v_evento;
    RETURN 'ATUALIZADO';
END;
$$;

-- Status que chegou antes de o envio central gravar o `wamid` (o provedor responde antes de
-- `concluir_envio_whatsapp` confirmar): fica guardado aqui e é aplicado quando o `wamid` for gravado.
-- Uma linha por (wamid, status); repetição não muda nada (vale o primeiro momento). Sem texto de
-- cliente nem telefone. Linhas que nunca casam com um envio (mensagem de outra origem) são
-- apagadas depois de 7 dias.
CREATE TABLE IF NOT EXISTS whatsapp_status_pendentes (
    wamid TEXT NOT NULL,
    estado TEXT NOT NULL,
    phone_number_id TEXT NOT NULL,
    momento TIMESTAMPTZ NOT NULL,
    erro_codigo TEXT,
    erro_resumo TEXT,
    recebido_em TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (wamid, estado),
    CONSTRAINT chk_whatsapp_status_pendentes_estado CHECK (estado IN ('sent', 'delivered', 'read', 'failed')),
    CONSTRAINT chk_whatsapp_status_pendentes_wamid CHECK (char_length(wamid) BETWEEN 1 AND 200),
    CONSTRAINT chk_whatsapp_status_pendentes_numero CHECK (phone_number_id ~ '^[0-9]{1,40}$'),
    CONSTRAINT chk_whatsapp_status_pendentes_codigo CHECK (erro_codigo IS NULL OR erro_codigo ~ '^[0-9]{1,10}$'),
    CONSTRAINT chk_whatsapp_status_pendentes_erro CHECK (char_length(COALESCE(erro_resumo, '')) <= 300)
);
CREATE INDEX IF NOT EXISTS idx_whatsapp_status_pendentes_recebido
    ON whatsapp_status_pendentes (recebido_em);

-- Resultado: NUMERO_DESCONHECIDO, IGNORADO (status ou dado inválido), SEM_ENVIO (o `wamid` é de uma
-- tentativa que não é deste número/empresa, ou duas tentativas o reivindicam), PENDENTE (nenhum
-- envio tem este `wamid` ainda: guardado para quando for gravado), DUPLICADO, ATUALIZADO, SEM_MUDANCA.
CREATE OR REPLACE FUNCTION public.whatsapp_webhook_registrar_status(
    p_phone_number_id TEXT,
    p_wamid TEXT,
    p_status TEXT,
    p_momento TIMESTAMPTZ,
    p_erro_codigo TEXT,
    p_erro_resumo TEXT
)
RETURNS TEXT
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_empresas INTEGER[];
    v_novo TEXT;
    v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento, statement_timestamp()), statement_timestamp());
    v_alvos BIGINT[];
    v_empresa INTEGER;
    v_codigo TEXT := NULLIF(regexp_replace(COALESCE(p_erro_codigo, ''), '[^0-9]', '', 'g'), '');
    v_resumo TEXT := NULLIF(left(btrim(COALESCE(p_erro_resumo, '')), 300), '');
BEGIN
    v_empresas := public.autoos_whatsapp_empresas_do_numero(p_phone_number_id);
    IF cardinality(v_empresas) = 0 THEN
        RETURN 'NUMERO_DESCONHECIDO';
    END IF;

    v_novo := CASE lower(COALESCE(p_status, ''))
                  WHEN 'sent' THEN 'ENVIADA' WHEN 'delivered' THEN 'ENTREGUE'
                  WHEN 'read' THEN 'LIDA' WHEN 'failed' THEN 'FALHOU' END;
    IF v_novo IS NULL OR p_wamid IS NULL OR char_length(btrim(p_wamid)) NOT BETWEEN 1 AND 200 THEN
        RETURN 'IGNORADO';
    END IF;

    -- Trava por `wamid` até o fim da transação: o status e a gravação do `wamid` em
    -- `concluir_envio_whatsapp` (gatilho abaixo) nunca se cruzam sem que um enxergue o outro.
    PERFORM pg_advisory_xact_lock(hashtext('whatsapp-wamid:' || btrim(p_wamid)));

    SELECT array_agg(t.id ORDER BY t.id) INTO v_alvos
    FROM (
        SELECT t.id FROM public.envios_whatsapp_tentativas t
        WHERE t.mensagem_externa_id = btrim(p_wamid)
          AND t.empresa_id = ANY (v_empresas)
          AND t.estado = 'ENVIADA'
          AND t.provedor_usado = 'CLOUD_API'
        LIMIT 2
    ) t;

    IF v_alvos IS NULL THEN
        -- Algum envio (de qualquer empresa ou estado) já tem este `wamid`? Então não é "ainda não
        -- gravado": não é deste número e não se guarda.
        IF EXISTS (SELECT 1 FROM public.envios_whatsapp_tentativas t WHERE t.mensagem_externa_id = btrim(p_wamid)) THEN
            RETURN 'SEM_ENVIO';
        END IF;
        DELETE FROM public.whatsapp_status_pendentes WHERE recebido_em < statement_timestamp() - INTERVAL '7 days';
        INSERT INTO public.whatsapp_status_pendentes (wamid, estado, phone_number_id, momento, erro_codigo, erro_resumo)
        VALUES (btrim(p_wamid), lower(p_status), btrim(p_phone_number_id), v_momento,
                CASE WHEN v_novo = 'FALHOU' THEN v_codigo END,
                CASE WHEN v_novo = 'FALHOU' THEN v_resumo END)
        ON CONFLICT (wamid, estado) DO NOTHING;
        RETURN 'PENDENTE';
    END IF;
    IF cardinality(v_alvos) <> 1 THEN
        RETURN 'SEM_ENVIO';
    END IF;

    SELECT empresa_id INTO v_empresa FROM public.envios_whatsapp_tentativas WHERE id = v_alvos[1];
    RETURN public.autoos_whatsapp_aplicar_status(v_alvos[1], v_empresa, btrim(p_wamid), p_status, v_momento, v_codigo, v_resumo);
END;
$$;

-- Aplica, na ordem (sent, delivered, read, failed), os status guardados para o `wamid` desta
-- tentativa, pelo mesmo caminho do webhook, e os apaga. Só vale se o número do status pertence à
-- empresa da tentativa. Roda no gatilho abaixo; uma falha aqui nunca desfaz a conclusão do envio.
CREATE OR REPLACE FUNCTION public.autoos_whatsapp_aplicar_pendentes()
RETURNS TRIGGER
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_pendente RECORD;
BEGIN
    IF TG_OP = 'UPDATE' THEN
        IF OLD.estado = 'ENVIADA' THEN
            RETURN NULL;
        END IF;
    END IF;
    BEGIN
        PERFORM pg_advisory_xact_lock(hashtext('whatsapp-wamid:' || NEW.mensagem_externa_id));
        FOR v_pendente IN
            SELECT p.wamid, p.estado, p.momento, p.erro_codigo, p.erro_resumo
            FROM public.whatsapp_status_pendentes p
            WHERE p.wamid = NEW.mensagem_externa_id
              AND NEW.empresa_id = ANY (public.autoos_whatsapp_empresas_do_numero(p.phone_number_id))
            ORDER BY CASE p.estado WHEN 'sent' THEN 1 WHEN 'delivered' THEN 2 WHEN 'read' THEN 3 ELSE 4 END
        LOOP
            PERFORM public.autoos_whatsapp_aplicar_status(
                NEW.id, NEW.empresa_id, v_pendente.wamid, v_pendente.estado,
                v_pendente.momento, v_pendente.erro_codigo, v_pendente.erro_resumo);
            DELETE FROM public.whatsapp_status_pendentes WHERE wamid = v_pendente.wamid AND estado = v_pendente.estado;
        END LOOP;
    EXCEPTION WHEN OTHERS THEN
        RAISE WARNING 'whatsapp_status_pendentes_nao_aplicados';
    END;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS trg_envios_whatsapp_aplicar_pendentes ON envios_whatsapp_tentativas;
CREATE TRIGGER trg_envios_whatsapp_aplicar_pendentes
    AFTER INSERT OR UPDATE OF estado, mensagem_externa_id ON envios_whatsapp_tentativas
    FOR EACH ROW
    WHEN (NEW.estado = 'ENVIADA' AND NEW.provedor_usado = 'CLOUD_API' AND NEW.mensagem_externa_id IS NOT NULL)
    EXECUTE FUNCTION public.autoos_whatsapp_aplicar_pendentes();

-- ─── Mensagem recebida ──────────────────────────────────────────────────────
-- Liga à OS, nesta ordem:
--   1. CONTEXTO: o cliente respondeu citando uma mensagem do envio central (context.id = wamid).
--   2. TELEFONE: exatamente uma OS em AGUARDANDO_APROVACAO, entre as empresas do número, tem este
--      telefone (no envio central, no cadastro da OS ou num contato ativo do cliente).
-- Duas ou mais OS candidatas = AMBIGUA: não liga a nenhuma. Sem OS e com uma só empresa no número,
-- a equipe é avisada sem OS (SEM_OS). Sem empresa definida (número compartilhado), nada é gravado
-- (IGNORADA). Resultado também pode ser NUMERO_DESCONHECIDO, INVALIDA ou DUPLICADO.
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

    -- 1. Mensagem citada.
    IF p_contexto_wamid IS NOT NULL AND btrim(p_contexto_wamid) <> '' THEN
        SELECT array_agg(DISTINCT t.empresa_id || ':' || p.equipamento_id) INTO v_alvos
        FROM public.envios_whatsapp_tentativas t
        JOIN public.envios_whatsapp_pedidos p ON p.id = t.pedido_id AND p.empresa_id = t.empresa_id
        WHERE t.mensagem_externa_id = btrim(p_contexto_wamid)
          AND t.empresa_id = ANY (v_empresas)
          AND t.provedor_usado = 'CLOUD_API';
        IF cardinality(v_alvos) = 1 THEN
            v_empresa := split_part(v_alvos[1], ':', 1)::INTEGER;
            v_equipamento := split_part(v_alvos[1], ':', 2)::INTEGER;
            v_resultado := 'LIGADA_CONTEXTO';
        END IF;
    END IF;

    -- 2. Telefone, só com uma OS candidata.
    IF v_equipamento IS NULL THEN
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
    ELSE
        INSERT INTO public.portal_alertas (empresa_id, equipamento_id, tipo, titulo, detalhe)
        VALUES
            (v_empresa, NULL, 'WHATSAPP_RECEBIDO',
             'Mensagem no WhatsApp sem OS identificada',
             left('De: +' || v_de || COALESCE(' (' || v_nome || ')', '')
                  || CASE WHEN v_resultado = 'AMBIGUA' THEN ' · mais de uma OS aguardando aprovação para este número' ELSE '' END
                  || ' · ' || v_trecho, 600));
    END IF;

    RETURN QUERY SELECT v_resultado, v_equipamento;
END;
$$;

-- ─── Permissões ─────────────────────────────────────────────────────────────
ALTER TABLE whatsapp_webhook_eventos ENABLE ROW LEVEL SECURITY;
ALTER TABLE envios_whatsapp_entregas ENABLE ROW LEVEL SECURITY;
-- Sem política: a tabela de pendentes não tem empresa (o status chega antes de saber a qual envio
-- pertence), então ninguém a lê; só as funções acima, que rodam como dono.
ALTER TABLE whatsapp_status_pendentes ENABLE ROW LEVEL SECURITY;
REVOKE ALL ON TABLE whatsapp_webhook_eventos FROM PUBLIC;
REVOKE ALL ON TABLE envios_whatsapp_entregas FROM PUBLIC;
REVOKE ALL ON TABLE whatsapp_status_pendentes FROM PUBLIC;

DROP POLICY IF EXISTS whatsapp_webhook_eventos_empresa ON whatsapp_webhook_eventos;
CREATE POLICY whatsapp_webhook_eventos_empresa ON whatsapp_webhook_eventos
    FOR ALL
    USING (empresa_id = current_setting('app.empresa_id', true)::INTEGER)
    WITH CHECK (empresa_id = current_setting('app.empresa_id', true)::INTEGER);

DROP POLICY IF EXISTS envios_whatsapp_entregas_empresa ON envios_whatsapp_entregas;
CREATE POLICY envios_whatsapp_entregas_empresa ON envios_whatsapp_entregas
    FOR ALL
    USING (empresa_id = current_setting('app.empresa_id', true)::INTEGER)
    WITH CHECK (empresa_id = current_setting('app.empresa_id', true)::INTEGER);

REVOKE ALL ON FUNCTION public.whatsapp_webhook_registrar_status(TEXT, TEXT, TEXT, TIMESTAMPTZ, TEXT, TEXT) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.whatsapp_webhook_registrar_mensagem(TEXT, TEXT, TEXT, TEXT, TEXT, TEXT, TIMESTAMPTZ) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.autoos_whatsapp_empresas_do_numero(TEXT) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.autoos_whatsapp_aplicar_status(BIGINT, INTEGER, TEXT, TEXT, TIMESTAMPTZ, TEXT, TEXT) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.autoos_whatsapp_aplicar_pendentes() FROM PUBLIC;

-- Só o webhook (service_role) executa as entradas; nenhuma tabela é concedida.
DO $$
DECLARE
    v_role TEXT;
BEGIN
    FOREACH v_role IN ARRAY ARRAY['anon', 'authenticated', 'service_role'] LOOP
        IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = v_role) THEN
            EXECUTE format('REVOKE ALL ON TABLE public.whatsapp_webhook_eventos FROM %I', v_role);
            EXECUTE format('REVOKE ALL ON TABLE public.envios_whatsapp_entregas FROM %I', v_role);
            EXECUTE format('REVOKE ALL ON TABLE public.whatsapp_status_pendentes FROM %I', v_role);
            EXECUTE format('REVOKE ALL ON FUNCTION public.autoos_whatsapp_aplicar_status(BIGINT, INTEGER, TEXT, TEXT, TIMESTAMPTZ, TEXT, TEXT) FROM %I', v_role);
            EXECUTE format('REVOKE ALL ON FUNCTION public.autoos_whatsapp_aplicar_pendentes() FROM %I', v_role);
            EXECUTE format('REVOKE ALL ON SEQUENCE public.whatsapp_webhook_eventos_id_seq FROM %I', v_role);
            EXECUTE format('REVOKE ALL ON FUNCTION public.whatsapp_webhook_registrar_status(TEXT, TEXT, TEXT, TIMESTAMPTZ, TEXT, TEXT) FROM %I', v_role);
            EXECUTE format('REVOKE ALL ON FUNCTION public.whatsapp_webhook_registrar_mensagem(TEXT, TEXT, TEXT, TEXT, TEXT, TEXT, TIMESTAMPTZ) FROM %I', v_role);
            EXECUTE format('REVOKE ALL ON FUNCTION public.autoos_whatsapp_empresas_do_numero(TEXT) FROM %I', v_role);
        END IF;
    END LOOP;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role') THEN
        EXECUTE 'GRANT EXECUTE ON FUNCTION public.whatsapp_webhook_registrar_status(TEXT, TEXT, TEXT, TIMESTAMPTZ, TEXT, TEXT) TO service_role';
        EXECUTE 'GRANT EXECUTE ON FUNCTION public.whatsapp_webhook_registrar_mensagem(TEXT, TEXT, TEXT, TEXT, TEXT, TEXT, TIMESTAMPTZ) TO service_role';
    END IF;
END;
$$;
