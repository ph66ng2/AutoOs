-- Portaria: CNPJ ou CPF obrigatório no formulário de triagem (26/12/2026).
-- Migration genérica: não grava dados de nenhuma empresa.
--
-- 1. portaria_contatos.cnpj aceita 11 dígitos (CPF) ou 14 (CNPJ).
-- 2. portaria_cpf_valido confere os dígitos verificadores do CPF.
-- 3. portaria_formatar_cnpj formata também o CPF (000.000.000-00).
-- 4. portaria_registrar_resposta_flow_interno persiste CPF válido, marca CPF_INVALIDO
--    sem consultar a Receita, e segue para AGUARDANDO_CONFIRMACAO. CONSULTAR_CNPJ
--    continua só para CNPJ de 14 dígitos válido. sem_cnpj vazio/ausente no payload
--    antigo mantém o fallback (reenvio uma vez, depois CNPJ_NAO_INFORMADO).
--
-- Idempotente: DROP CONSTRAINT IF EXISTS + CREATE OR REPLACE.

-- 1. CPF ou CNPJ na coluna cnpj
ALTER TABLE public.portaria_contatos DROP CONSTRAINT IF EXISTS chk_portaria_contatos_cnpj;
ALTER TABLE public.portaria_contatos ADD CONSTRAINT chk_portaria_contatos_cnpj
    CHECK (cnpj IS NULL OR cnpj ~ '^[0-9]{11}$' OR cnpj ~ '^[0-9]{14}$');

-- 2. Validador de CPF (módulo 11, recusa repetição do mesmo dígito)
CREATE OR REPLACE FUNCTION public.portaria_cpf_valido(p_cpf TEXT)
RETURNS BOOLEAN
LANGUAGE plpgsql IMMUTABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v TEXT := COALESCE(p_cpf, '');
    v_soma INTEGER;
    v_dv INTEGER;
BEGIN
    IF v !~ '^[0-9]{11}$' OR v ~ '^(.)\1{10}$' THEN
        RETURN FALSE;
    END IF;
    v_soma := 0;
    FOR i IN 1..9 LOOP
        v_soma := v_soma + substr(v, i, 1)::INTEGER * (11 - i);
    END LOOP;
    v_dv := CASE WHEN v_soma % 11 < 2 THEN 0 ELSE 11 - v_soma % 11 END;
    IF v_dv <> substr(v, 10, 1)::INTEGER THEN
        RETURN FALSE;
    END IF;
    v_soma := 0;
    FOR i IN 1..10 LOOP
        v_soma := v_soma + substr(v, i, 1)::INTEGER * (12 - i);
    END LOOP;
    v_dv := CASE WHEN v_soma % 11 < 2 THEN 0 ELSE 11 - v_soma % 11 END;
    RETURN v_dv = substr(v, 11, 1)::INTEGER;
END;
$$;

REVOKE ALL ON FUNCTION public.portaria_cpf_valido(TEXT) FROM PUBLIC;
DO $$
DECLARE
    v_role TEXT;
BEGIN
    FOREACH v_role IN ARRAY ARRAY['anon', 'authenticated', 'service_role'] LOOP
        IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = v_role) THEN
            EXECUTE format('REVOKE ALL ON FUNCTION public.portaria_cpf_valido(TEXT) FROM %I', v_role);
        END IF;
    END LOOP;
END;
$$;

-- 3. Formatação de CNPJ (14) e CPF (11)
CREATE OR REPLACE FUNCTION public.portaria_formatar_cnpj(p_cnpj TEXT)
RETURNS TEXT
LANGUAGE sql IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT CASE
        WHEN p_cnpj ~ '^[0-9]{14}$' THEN
            substr(p_cnpj, 1, 2) || '.' || substr(p_cnpj, 3, 3) || '.' || substr(p_cnpj, 6, 3)
            || '/' || substr(p_cnpj, 9, 4) || '-' || substr(p_cnpj, 13, 2)
        WHEN p_cnpj ~ '^[0-9]{11}$' THEN
            substr(p_cnpj, 1, 3) || '.' || substr(p_cnpj, 4, 3) || '.' || substr(p_cnpj, 7, 3)
            || '-' || substr(p_cnpj, 10, 2)
    END
$$;

-- 4. Resposta do Flow: CPF válido vai direto à confirmação (sem CONSULTAR_CNPJ).
-- `p_resposta` = response_json (cnpj, nome_contato, whatsapp_contato; sem_cnpj ainda é lido
-- por compatibilidade com Flows antigos).
CREATE OR REPLACE FUNCTION public.portaria_registrar_resposta_flow_interno(
    p_phone_number_id TEXT,
    p_wamid TEXT,
    p_de TEXT,
    p_wa_user_id TEXT,
    p_flow_token TEXT,
    p_resposta JSONB,
    p_momento TIMESTAMPTZ,
    p_token_e_hash BOOLEAN
)
RETURNS TABLE (resultado TEXT, sessao_id BIGINT, acao TEXT)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
#variable_conflict use_column
DECLARE
    v_cfg public.portaria_config%ROWTYPE;
    v_s public.portaria_sessoes%ROWTYPE;
    v_wamid TEXT := btrim(COALESCE(p_wamid, ''));
    v_de TEXT := regexp_replace(COALESCE(p_de, ''), '[^0-9]', '', 'g');
    v_chave TEXT;
    v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento, statement_timestamp()), statement_timestamp());
    v_token TEXT;
    v_inserido TEXT;
    v_sessao BIGINT;
    v_cnpj TEXT;
    v_sem_cnpj BOOLEAN;
    v_nome TEXT;
    v_whats TEXT;
    v_marcas TEXT[] := '{}';
    v_cache public.portaria_cnpj_cache%ROWTYPE;
    v_contato BIGINT;
    v_formulario CONSTANT TEXT[] := ARRAY['CNPJ_INVALIDO', 'CPF_INVALIDO', 'CNPJ_NAO_ENCONTRADO', 'CNPJ_INATIVO', 'CONCORRENTE',
        'SEM_CNPJ', 'CNPJ_NAO_INFORMADO', 'CONSULTA_INDISPONIVEL', 'NUMERO_DIFERENTE_DO_CADASTRO'];
    v_acao TEXT;
BEGIN
    SELECT * INTO v_cfg FROM public.portaria_config c WHERE c.phone_number_id = btrim(COALESCE(p_phone_number_id, ''));
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'NUMERO_DESCONHECIDO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    v_chave := public.portaria_chave(v_de, p_wa_user_id);
    IF char_length(v_wamid) NOT BETWEEN 1 AND 200 OR v_chave IS NULL
       OR p_resposta IS NULL OR jsonb_typeof(p_resposta) <> 'object' OR octet_length(p_resposta::TEXT) > 4000 THEN
        RETURN QUERY SELECT 'INVALIDA'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    v_token := btrim(COALESCE(NULLIF(p_flow_token, ''), p_resposta ->> 'flow_token', ''));

    PERFORM public.portaria_travar_conversa(v_cfg.empresa_id, v_chave);

    INSERT INTO public.portaria_eventos (wamid, empresa_id, telefone_chave, origem, tipo, momento)
    VALUES (v_wamid, v_cfg.empresa_id, v_chave, 'CLIENTE', 'nfm_reply', v_momento)
    ON CONFLICT (wamid) DO NOTHING
    RETURNING wamid INTO v_inserido;
    IF v_inserido IS NULL THEN
        RETURN QUERY SELECT 'DUPLICADO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;

    v_sessao := public.portaria_sessao_aberta(v_cfg.empresa_id, v_chave);
    IF v_sessao IS NULL THEN
        RETURN QUERY SELECT 'SEM_SESSAO'::TEXT, NULL::BIGINT, NULL::TEXT;
        RETURN;
    END IF;
    UPDATE public.portaria_sessoes s
    SET ultima_entrada_em = GREATEST(s.ultima_entrada_em, v_momento), atualizado_em = statement_timestamp()
    WHERE s.id = v_sessao
    RETURNING * INTO v_s;
    UPDATE public.portaria_eventos e SET sessao_id = v_sessao WHERE e.wamid = v_wamid;

    IF (NOT p_token_e_hash AND (char_length(v_token) NOT BETWEEN 16 AND 200
            OR encode(sha256(convert_to(v_token, 'UTF8')), 'hex') <> ALL (v_s.flow_tokens_hash)))
       OR (p_token_e_hash AND (char_length(v_token) <> 64 OR v_token <> ALL (v_s.flow_tokens_hash))) THEN
        RETURN QUERY SELECT 'TOKEN_INVALIDO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    -- Mesma checagem do botão: na sessão ou, numa sessão substituta humana só por eco ainda
    -- não confirmado (estado_antes_eco), em outra sessão da mesma conversa.
    IF v_s.estado = 'EM_ATENDIMENTO_HUMANO'
       AND EXISTS (SELECT 1 FROM public.portaria_acoes a JOIN public.portaria_sessoes sa ON sa.id = a.sessao_id
                   WHERE a.estado = 'ENVIANDO'
                     AND (a.sessao_id = v_sessao
                          OR (sa.empresa_id = v_cfg.empresa_id AND sa.telefone_chave = v_chave
                              AND v_s.estado_antes_eco IS NOT NULL))) THEN
        INSERT INTO public.portaria_entradas_pendentes_eco
            (wamid, empresa_id, sessao_id, phone_number_id, de, wa_user_id, tipo, argumento, momento, flow_token_hash)
        VALUES (v_wamid, v_cfg.empresa_id, v_sessao, btrim(p_phone_number_id), v_de, p_wa_user_id,
                'flow', jsonb_build_object('resposta', CASE
                    WHEN jsonb_typeof(p_resposta -> 'resposta') = 'object'
                    THEN jsonb_set(p_resposta - 'flow_token', '{resposta}', (p_resposta -> 'resposta') - 'flow_token')
                    ELSE p_resposta - 'flow_token' END), v_momento,
                CASE WHEN p_token_e_hash THEN v_token ELSE encode(sha256(convert_to(v_token, 'UTF8')), 'hex') END)
        ON CONFLICT (wamid) DO NOTHING;
        RETURN QUERY SELECT 'HUMANO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    IF NOT v_cfg.ativa OR v_cfg.modo_observacao THEN
        RETURN QUERY SELECT 'OBSERVACAO'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;
    IF v_s.estado <> 'AGUARDANDO_FORMULARIO' THEN
        RETURN QUERY SELECT 'IGNORADA'::TEXT, v_sessao, NULL::TEXT;
        RETURN;
    END IF;

    v_cnpj := regexp_replace(COALESCE(p_resposta ->> 'cnpj', ''), '[^0-9]', '', 'g');
    v_sem_cnpj := lower(btrim(COALESCE(p_resposta ->> 'sem_cnpj', 'false'))) IN ('true', '1', 'sim', 'yes');
    v_nome := public.portaria_texto(p_resposta ->> 'nome_contato', 80);
    v_whats := regexp_replace(COALESCE(p_resposta ->> 'whatsapp_contato', ''), '[^0-9]', '', 'g');
    IF char_length(v_whats) NOT BETWEEN 8 AND 20 THEN
        v_whats := NULL;
    END IF;

    -- Documento vazio sem "não possuo CNPJ" (Flow antigo): pergunta de novo uma vez, depois segue marcado.
    IF v_cnpj = '' AND NOT v_sem_cnpj AND v_s.tentativas_cnpj = 0 AND v_s.reenvios_flow < 2 THEN
        UPDATE public.portaria_sessoes
        SET tentativas_cnpj = tentativas_cnpj + 1, reenvios_flow = reenvios_flow + 1, atualizado_em = statement_timestamp()
        WHERE id = v_sessao;
        PERFORM public.portaria_cancelar_pendentes(v_sessao, 'FORMULARIO_RECEBIDO', ARRAY['LEMBRETE', 'REENVIAR_FLOW', 'SAUDACAO_FLOW']);
        PERFORM public.portaria_enfileirar(v_sessao, 'REENVIAR_FLOW', jsonb_build_object('motivo', 'CNPJ_NAO_INFORMADO'));
        RETURN QUERY SELECT 'PEDIR_CNPJ'::TEXT, v_sessao, 'REENVIAR_FLOW'::TEXT;
        RETURN;
    END IF;

    IF v_cnpj <> '' THEN
        IF char_length(v_cnpj) = 11 THEN
            IF NOT public.portaria_cpf_valido(v_cnpj) THEN
                v_marcas := array_append(v_marcas, 'CPF_INVALIDO');
            END IF;
        ELSIF NOT public.portaria_cnpj_valido(v_cnpj) THEN
            v_marcas := array_append(v_marcas, 'CNPJ_INVALIDO');
        ELSIF EXISTS (SELECT 1 FROM public.portaria_concorrentes k
                      WHERE k.empresa_id = v_cfg.empresa_id AND k.cnpj = v_cnpj) THEN
            v_marcas := array_append(v_marcas, 'CONCORRENTE');
        END IF;
    ELSIF v_sem_cnpj THEN
        v_marcas := array_append(v_marcas, 'SEM_CNPJ');
    ELSE
        v_marcas := array_append(v_marcas, 'CNPJ_NAO_INFORMADO');
    END IF;
    IF v_whats IS NOT NULL AND public.autoos_whatsapp_chave_telefone(v_whats) IS DISTINCT FROM v_chave THEN
        v_marcas := array_append(v_marcas, 'NUMERO_DIFERENTE_DO_CADASTRO');
    END IF;

    INSERT INTO public.portaria_contatos AS pc
        (empresa_id, telefone_chave, cliente_id, cnpj, nome_contato, whatsapp_contato, marcacoes)
    VALUES
        (v_cfg.empresa_id, v_chave, v_s.cliente_id,
         CASE WHEN v_cnpj ~ '^[0-9]{11}$' OR v_cnpj ~ '^[0-9]{14}$' THEN v_cnpj END, v_nome, v_whats, v_marcas)
    ON CONFLICT (empresa_id, telefone_chave) DO UPDATE
    SET cnpj = EXCLUDED.cnpj,
        cliente_id = COALESCE(EXCLUDED.cliente_id, pc.cliente_id),
        nome_contato = COALESCE(EXCLUDED.nome_contato, pc.nome_contato),
        whatsapp_contato = COALESCE(EXCLUDED.whatsapp_contato, pc.whatsapp_contato),
        marcacoes = EXCLUDED.marcacoes,
        razao_social = CASE WHEN pc.cnpj IS NOT DISTINCT FROM EXCLUDED.cnpj THEN pc.razao_social END,
        nome_fantasia = CASE WHEN pc.cnpj IS NOT DISTINCT FROM EXCLUDED.cnpj THEN pc.nome_fantasia END,
        situacao_cnpj = CASE WHEN pc.cnpj IS NOT DISTINCT FROM EXCLUDED.cnpj THEN pc.situacao_cnpj END,
        verificado_em = CASE WHEN pc.cnpj IS NOT DISTINCT FROM EXCLUDED.cnpj THEN pc.verificado_em END,
        atualizado_em = statement_timestamp()
    RETURNING pc.id INTO v_contato;

    UPDATE public.portaria_sessoes s
    SET contato_id = v_contato,
        nome_tratamento = COALESCE(v_nome, s.nome_tratamento),
        tentativas_cnpj = s.tentativas_cnpj + 1,
        marcacoes = ARRAY(SELECT m FROM unnest(s.marcacoes) AS u(m) WHERE NOT (m = ANY (v_formulario))) || v_marcas,
        estado = 'AGUARDANDO_CONFIRMACAO', tentativas_invalidas = 0,
        atualizado_em = statement_timestamp()
    WHERE s.id = v_sessao;
    PERFORM public.portaria_cancelar_pendentes(v_sessao, 'FORMULARIO_RECEBIDO', ARRAY['LEMBRETE', 'REENVIAR_FLOW', 'SAUDACAO_FLOW']);

    IF v_cnpj <> '' AND public.portaria_cnpj_valido(v_cnpj) THEN
        SELECT * INTO v_cache FROM public.portaria_cnpj_cache k
        WHERE k.cnpj = v_cnpj AND k.consultado_em > statement_timestamp() - INTERVAL '30 days';
        IF FOUND THEN
            v_acao := public.portaria_aplicar_consulta(v_sessao, 'ENCONTRADO', v_cache.razao_social, v_cache.nome_fantasia, v_cache.situacao);
            RETURN QUERY SELECT 'CONFIRMAR_EMPRESA'::TEXT, v_sessao, v_acao;
            RETURN;
        END IF;
        PERFORM public.portaria_enfileirar(v_sessao, 'CONSULTAR_CNPJ', jsonb_build_object('cnpj', v_cnpj));
        RETURN QUERY SELECT 'CONSULTAR_CNPJ'::TEXT, v_sessao, 'CONSULTAR_CNPJ'::TEXT;
        RETURN;
    END IF;

    PERFORM public.portaria_enfileirar(v_sessao, 'CONFIRMAR_EMPRESA', public.portaria_payload_confirmacao(v_sessao));
    RETURN QUERY SELECT 'CONFIRMAR_EMPRESA'::TEXT, v_sessao, 'CONFIRMAR_EMPRESA'::TEXT;
END;
$$;
