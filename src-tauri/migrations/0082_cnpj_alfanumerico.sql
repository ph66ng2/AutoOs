-- CNPJ alfanumérico (IN RFB 2.229/2024), 30/12/2026.
-- Migration genérica: não grava nem altera dados de nenhuma empresa.
--
-- O CNPJ tem 14 posições: as 12 primeiras (raiz e filial) aceitam 0-9 e A-Z; os 2 dígitos
-- verificadores são sempre números. O CNPJ só de números é o caso particular de sempre e tudo o
-- que já está gravado continua válido. CPF continua com 11 dígitos.
--
-- 1. autoos_documento_normalizado: CPF/CNPJ sem máscara e com letras em maiúsculas.
-- 2. Portaria: CHECKs, validador, máscara, resposta do Flow, consulta e cache aceitam letras.
-- 3. Portal do Cliente: entrada, senha repetida e documento exibido comparam pela função nova.
--    autoos_portal_digitos fica como está: também é usada para telefone.
--
-- As funções recriadas são cópias das versões vigentes (0036, 0038, 0039, 0074 e 0080) em que só
-- mudou a leitura do documento. CREATE OR REPLACE preserva as concessões.
-- Idempotente: DROP CONSTRAINT IF EXISTS + CREATE OR REPLACE.

-- ─── 1. Normalização ────────────────────────────────────────────────────────
-- Mesma regra de `commands/documento.rs` e `src/lib/documento.ts`: tira o rótulo e a máscara e nunca
-- descarta letra. Com letra fora do formato de CNPJ, o valor continua com ela e é recusado por quem
-- confere; "529982247A25" não pode virar o CPF 52998224725. Só aqui, texto sem nenhum número
-- ("não tenho") volta vazio, como antes: é documento não informado.
CREATE OR REPLACE FUNCTION public.autoos_documento_normalizado(p_valor TEXT)
RETURNS TEXT
LANGUAGE sql IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT CASE WHEN d.v ~ '[0-9]' THEN d.v ELSE '' END
    FROM (SELECT upper(regexp_replace(
              regexp_replace(COALESCE(p_valor, ''), '^\s*(cpf|cnpj)(?![0-9a-z])', '', 'i'),
              '[^0-9A-Za-z]', '', 'g')) AS v) d
$$;

REVOKE ALL ON FUNCTION public.autoos_documento_normalizado(TEXT) FROM PUBLIC;
DO $$
DECLARE
    v_role TEXT;
BEGIN
    FOREACH v_role IN ARRAY ARRAY['anon', 'authenticated', 'service_role'] LOOP
        IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = v_role) THEN
            EXECUTE format('REVOKE ALL ON FUNCTION public.autoos_documento_normalizado(TEXT) FROM %I', v_role);
        END IF;
    END LOOP;
END;
$$;

-- ─── 2. Portaria ────────────────────────────────────────────────────────────
ALTER TABLE public.portaria_concorrentes DROP CONSTRAINT IF EXISTS chk_portaria_concorrentes_cnpj;
ALTER TABLE public.portaria_concorrentes ADD CONSTRAINT chk_portaria_concorrentes_cnpj
    CHECK (cnpj ~ '^[0-9A-Z]{12}[0-9]{2}$');

ALTER TABLE public.portaria_contatos DROP CONSTRAINT IF EXISTS chk_portaria_contatos_cnpj;
ALTER TABLE public.portaria_contatos ADD CONSTRAINT chk_portaria_contatos_cnpj
    CHECK (cnpj IS NULL OR cnpj ~ '^[0-9]{11}$' OR cnpj ~ '^[0-9A-Z]{12}[0-9]{2}$');

ALTER TABLE public.portaria_cnpj_cache DROP CONSTRAINT IF EXISTS chk_portaria_cnpj_cache_cnpj;
ALTER TABLE public.portaria_cnpj_cache ADD CONSTRAINT chk_portaria_cnpj_cache_cnpj
    CHECK (cnpj ~ '^[0-9A-Z]{12}[0-9]{2}$');

-- Dígitos verificadores do CNPJ numérico ou alfanumérico (recusa o de um caractere só repetido).
-- O valor de cada caractere é o código ASCII menos 48: "7" vale 7, "A" vale 17 e "Z" vale 42.
CREATE OR REPLACE FUNCTION public.portaria_cnpj_valido(p_cnpj TEXT)
RETURNS BOOLEAN
LANGUAGE plpgsql IMMUTABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v TEXT := COALESCE(p_cnpj, '');
    v_pesos1 INTEGER[] := ARRAY[5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
    v_pesos2 INTEGER[] := ARRAY[6, 5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
    v_soma INTEGER;
    v_dv INTEGER;
BEGIN
    IF v !~ '^[0-9A-Z]{12}[0-9]{2}$' OR v ~ '^(.)\1{13}$' THEN
        RETURN FALSE;
    END IF;
    v_soma := 0;
    FOR i IN 1..12 LOOP
        v_soma := v_soma + (ascii(substr(v, i, 1)) - 48) * v_pesos1[i];
    END LOOP;
    v_dv := CASE WHEN v_soma % 11 < 2 THEN 0 ELSE 11 - v_soma % 11 END;
    IF v_dv <> substr(v, 13, 1)::INTEGER THEN
        RETURN FALSE;
    END IF;
    v_soma := 0;
    FOR i IN 1..13 LOOP
        v_soma := v_soma + (ascii(substr(v, i, 1)) - 48) * v_pesos2[i];
    END LOOP;
    v_dv := CASE WHEN v_soma % 11 < 2 THEN 0 ELSE 11 - v_soma % 11 END;
    RETURN v_dv = substr(v, 14, 1)::INTEGER;
END;
$$;

-- Máscara de CNPJ (14 posições) e CPF (11 dígitos).
CREATE OR REPLACE FUNCTION public.portaria_formatar_cnpj(p_cnpj TEXT)
RETURNS TEXT
LANGUAGE sql IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT CASE
        WHEN p_cnpj ~ '^[0-9A-Z]{12}[0-9]{2}$' THEN
            substr(p_cnpj, 1, 2) || '.' || substr(p_cnpj, 3, 3) || '.' || substr(p_cnpj, 6, 3)
            || '/' || substr(p_cnpj, 9, 4) || '-' || substr(p_cnpj, 13, 2)
        WHEN p_cnpj ~ '^[0-9]{11}$' THEN
            substr(p_cnpj, 1, 3) || '.' || substr(p_cnpj, 4, 3) || '.' || substr(p_cnpj, 7, 3)
            || '-' || substr(p_cnpj, 10, 2)
    END
$$;

-- Resposta do Flow: igual à 0080, com o documento lido pela normalização nova.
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

    v_cnpj := public.autoos_documento_normalizado(p_resposta ->> 'cnpj');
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
         CASE WHEN v_cnpj ~ '^[0-9]{11}$' OR v_cnpj ~ '^[0-9A-Z]{12}[0-9]{2}$' THEN v_cnpj END, v_nome, v_whats, v_marcas)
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

CREATE OR REPLACE FUNCTION public.portaria_cnpj_cache_obter(p_cnpj TEXT)
RETURNS TABLE (cnpj TEXT, razao_social TEXT, nome_fantasia TEXT, situacao TEXT, municipio TEXT, uf TEXT, fonte TEXT, consultado_em TIMESTAMPTZ)
LANGUAGE sql STABLE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
    SELECT k.cnpj, k.razao_social, k.nome_fantasia, k.situacao, k.municipio, k.uf, k.fonte, k.consultado_em
    FROM public.portaria_cnpj_cache k
    WHERE k.cnpj = public.autoos_documento_normalizado(p_cnpj)
      AND k.consultado_em > statement_timestamp() - INTERVAL '30 days'
$$;

CREATE OR REPLACE FUNCTION public.portaria_cnpj_cache_gravar(
    p_cnpj TEXT,
    p_razao_social TEXT,
    p_nome_fantasia TEXT,
    p_situacao TEXT,
    p_municipio TEXT,
    p_uf TEXT,
    p_fonte TEXT
)
RETURNS VOID
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_cnpj TEXT := public.autoos_documento_normalizado(p_cnpj);
    v_uf TEXT := upper(btrim(COALESCE(p_uf, '')));
BEGIN
    IF NOT public.portaria_cnpj_valido(v_cnpj) THEN
        RAISE EXCEPTION 'CNPJ_INVALIDO';
    END IF;
    IF upper(COALESCE(p_fonte, '')) NOT IN ('BRASILAPI', 'RECEITAWS') THEN
        RAISE EXCEPTION 'FONTE_INVALIDA';
    END IF;
    INSERT INTO public.portaria_cnpj_cache AS k (cnpj, razao_social, nome_fantasia, situacao, municipio, uf, fonte, consultado_em)
    VALUES (v_cnpj, public.portaria_texto(p_razao_social, 200), public.portaria_texto(p_nome_fantasia, 200),
            upper(public.portaria_texto(p_situacao, 60)), public.portaria_texto(p_municipio, 100),
            CASE WHEN v_uf ~ '^[A-Z]{2}$' THEN v_uf END, upper(p_fonte), statement_timestamp())
    ON CONFLICT (cnpj) DO UPDATE
    SET razao_social = EXCLUDED.razao_social, nome_fantasia = EXCLUDED.nome_fantasia, situacao = EXCLUDED.situacao,
        municipio = EXCLUDED.municipio, uf = EXCLUDED.uf, fonte = EXCLUDED.fonte, consultado_em = EXCLUDED.consultado_em;
END;
$$;

CREATE OR REPLACE FUNCTION public.portaria_registrar_consulta_cnpj(
    p_sessao BIGINT,
    p_cnpj_consultado TEXT,
    p_resultado TEXT,
    p_razao_social TEXT DEFAULT NULL,
    p_nome_fantasia TEXT DEFAULT NULL,
    p_situacao TEXT DEFAULT NULL,
    p_municipio TEXT DEFAULT NULL,
    p_uf TEXT DEFAULT NULL,
    p_fonte TEXT DEFAULT NULL
)
RETURNS TEXT
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s public.portaria_sessoes%ROWTYPE;
    v_cnpj TEXT;
BEGIN
    IF p_resultado IS NULL OR p_resultado NOT IN ('ENCONTRADO', 'NAO_ENCONTRADO', 'INDISPONIVEL') THEN
        RAISE EXCEPTION 'RESULTADO_INVALIDO';
    END IF;
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao;
    IF NOT FOUND THEN
        RETURN 'SEM_SESSAO';
    END IF;
    PERFORM public.portaria_travar_conversa(v_s.empresa_id, v_s.telefone_chave);
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id = p_sessao FOR UPDATE;
    SELECT pc.cnpj INTO v_cnpj FROM public.portaria_contatos pc WHERE pc.id = v_s.contato_id AND pc.empresa_id = v_s.empresa_id;
    IF v_cnpj IS NULL OR v_cnpj IS DISTINCT FROM public.autoos_documento_normalizado(p_cnpj_consultado) THEN
        RETURN 'IGNORADA';
    END IF;
    IF p_resultado = 'ENCONTRADO' AND p_fonte IS NOT NULL THEN
        PERFORM public.portaria_cnpj_cache_gravar(v_cnpj, p_razao_social, p_nome_fantasia, p_situacao, p_municipio, p_uf, p_fonte);
    END IF;
    RETURN COALESCE(public.portaria_aplicar_consulta(p_sessao, p_resultado, p_razao_social, p_nome_fantasia, p_situacao), 'IGNORADA');
END;
$$;

-- ─── 3. Portal do Cliente ───────────────────────────────────────────────────
CREATE OR REPLACE FUNCTION public.portal_definir_senha_contato(
    p_empresa_id INTEGER,
    p_contato_id INTEGER,
    p_senha TEXT,
    p_profile_id INTEGER
)
RETURNS TIMESTAMPTZ
LANGUAGE plpgsql
VOLATILE
SET search_path = pg_catalog, public, extensions
AS $$
DECLARE
    v_c RECORD;
    v_agora TIMESTAMPTZ := statement_timestamp();
BEGIN
    SELECT * INTO v_c FROM public.cliente_contatos
    WHERE id = p_contato_id AND empresa_id = p_empresa_id AND ativo
    FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'CONTATO_INDISPONIVEL';
    END IF;

    IF p_senha IS NULL THEN
        UPDATE public.cliente_contatos
        SET portal_senha_hash = NULL, portal_senha_definida_em = NULL,
            portal_senha_definida_por_profile_id = NULL, atualizado_em = NOW()
        WHERE id = v_c.id;
        RETURN NULL;
    END IF;

    IF v_c.portal_acesso = 'NENHUM' THEN
        RAISE EXCEPTION 'CONTATO_SEM_ACESSO';
    END IF;
    IF NOT public.autoos_portal_senha_valida(p_senha) THEN
        RAISE EXCEPTION 'SENHA_FRACA';
    END IF;
    -- Todos os contatos do mesmo CPF/CNPJ (inclusive cadastros em outras empresas).
    PERFORM 1
    FROM public.cliente_contatos o
    JOIN public.clientes cl ON cl.id = o.cliente_id AND cl.empresa_id = o.empresa_id
    JOIN public.clientes meu ON meu.id = v_c.cliente_id
    WHERE o.id <> v_c.id AND o.ativo AND o.portal_senha_hash IS NOT NULL
      AND COALESCE(cl.ativo, TRUE)
      AND (cl.id = meu.id
           OR (public.autoos_documento_normalizado(COALESCE(meu.documento, meu.cpf_cnpj)) ~ '^([0-9]{11}|[0-9A-Z]{12}[0-9]{2})$'
               AND public.autoos_documento_normalizado(COALESCE(cl.documento, cl.cpf_cnpj))
                   = public.autoos_documento_normalizado(COALESCE(meu.documento, meu.cpf_cnpj))))
      AND crypt(p_senha, o.portal_senha_hash) = o.portal_senha_hash;
    IF FOUND THEN
        RAISE EXCEPTION 'SENHA_REPETIDA';
    END IF;

    UPDATE public.cliente_contatos
    SET portal_senha_hash = crypt(p_senha, gen_salt('bf', 10)),
        portal_senha_definida_em = v_agora,
        portal_senha_definida_por_profile_id = p_profile_id,
        atualizado_em = NOW()
    WHERE id = v_c.id;
    RETURN v_agora;
END;
$$;

CREATE OR REPLACE FUNCTION public.portal_entrar_senha(
    p_documento TEXT,
    p_senha TEXT,
    p_nova_sessao_hash TEXT
)
RETURNS JSONB
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public, extensions
AS $$
DECLARE
    v_config RECORD;
    v_doc TEXT := public.autoos_documento_normalizado(p_documento);
    v_c RECORD;
    v_achado RECORD;
    v_achados INTEGER := 0;
    v_candidatos INTEGER := 0;
    v_expira TIMESTAMPTZ;
    v_agora TIMESTAMPTZ := statement_timestamp();
BEGIN
    SELECT * INTO v_config FROM public.portal_cliente_config WHERE singleton = TRUE;
    IF p_nova_sessao_hash IS NULL OR p_nova_sessao_hash !~ '^[0-9a-f]{64}$' THEN
        RAISE EXCEPTION 'SESSAO_INVALIDA';
    END IF;
    IF v_doc !~ '^([0-9]{11}|[0-9A-Z]{12}[0-9]{2})$' OR p_senha IS NULL OR octet_length(p_senha) > 72 THEN
        RETURN jsonb_build_object('resultado', 'INVALIDO');
    END IF;

    FOR v_c IN
        SELECT c.id, c.empresa_id, c.cliente_id, c.nome, c.portal_acesso, c.portal_senha_hash
        FROM public.clientes cl
        JOIN public.cliente_contatos c ON c.cliente_id = cl.id AND c.empresa_id = cl.empresa_id
        WHERE COALESCE(cl.ativo, TRUE) AND cl.empresa_id IS NOT NULL
          AND (public.autoos_documento_normalizado(cl.documento) = v_doc OR public.autoos_documento_normalizado(cl.cpf_cnpj) = v_doc)
          AND c.ativo AND c.portal_acesso <> 'NENHUM' AND c.portal_senha_hash IS NOT NULL
    LOOP
        v_candidatos := v_candidatos + 1;
        IF crypt(p_senha, v_c.portal_senha_hash) = v_c.portal_senha_hash THEN
            v_achados := v_achados + 1;
            v_achado := v_c;
        END IF;
    END LOOP;
    -- Mesmo custo de bcrypt quando o documento não tem senha cadastrada.
    IF v_candidatos = 0 THEN
        PERFORM crypt(p_senha, '$2a$10$Sp6ULFbzsJ7.LiOcTg5M1uMGnl3N8Lxhivn6tUB.I9uJ0NymrU8Sy');
    END IF;
    IF v_achados <> 1 THEN
        RETURN jsonb_build_object('resultado', 'INVALIDO');
    END IF;
    -- Só depois da senha conferida: o aviso de pausa não revela nada a quem não a conhece.
    IF NOT public.autoos_portal_ligado(v_achado.empresa_id) THEN
        RAISE EXCEPTION 'PORTAL_PAUSADO';
    END IF;

    INSERT INTO public.portal_sessoes
        (token_hash, empresa_id, cliente_id, contato_id, expira_em, verificada_em, ultimo_acesso_em, metodo)
    VALUES
        (p_nova_sessao_hash, v_achado.empresa_id, v_achado.cliente_id, v_achado.id,
         v_agora + make_interval(hours => v_config.sessao_horas), v_agora, v_agora, 'SENHA')
    RETURNING expira_em INTO v_expira;

    RETURN jsonb_build_object(
        'resultado', 'OK',
        'contato', v_achado.nome,
        'acesso', v_achado.portal_acesso,
        'expiraEm', v_expira,
        'metodo', 'SENHA'
    );
END;
$$;

CREATE OR REPLACE FUNCTION public.portal_detalhe_atendimento(p_sessao_hash TEXT, p_equipamento_id INTEGER)
RETURNS JSONB
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    v_s RECORD;
    v_e RECORD;
    v_v RECORD;
    v_r RECORD;
    v_aceite BOOLEAN;
    v_config RECORD;
    v_estado_orc TEXT;
    v_orcamento JSONB;
    v_servicos JSONB;
    v_pecas JSONB;
    v_solicitacoes JSONB;
    v_contato JSONB;
    v_cliente JSONB;
    v_etapas JSONB;
    v_fotos JSONB;
    v_historico JSONB;
    v_tem_telefone BOOLEAN;
    v_tem_email BOOLEAN;
    v_recebido TIMESTAMPTZ;
    v_ini_verif TIMESTAMPTZ;
    v_fim_verif TIMESTAMPTZ;
    v_publicado TIMESTAMPTZ;
    v_janela INTEGER := public.autoos_portal_janela_minutos();
BEGIN
    SELECT * INTO v_s FROM public.autoos_portal_sessao(p_sessao_hash);
    PERFORM public.portal_efetivar_respostas_vencidas(10, v_s.s_empresa_id, v_s.s_cliente_id);
    SELECT * INTO v_config FROM public.portal_cliente_config WHERE singleton = TRUE;
    SELECT * INTO v_e FROM public.equipamentos
    WHERE id = p_equipamento_id AND empresa_id = v_s.s_empresa_id AND cliente_id = v_s.s_cliente_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'ATENDIMENTO_INDISPONIVEL';
    END IF;
    v_aceite := public.autoos_portal_respostas_ligadas(v_e.empresa_id);

    SELECT * INTO v_v FROM public.orcamento_versoes
    WHERE equipamento_id = v_e.id AND empresa_id = v_e.empresa_id
    ORDER BY versao DESC LIMIT 1;

    IF v_v.id IS NOT NULL THEN
        SELECT * INTO v_r FROM public.orcamento_respostas WHERE versao_id = v_v.id ORDER BY id DESC LIMIT 1;

        v_estado_orc := CASE
            WHEN v_r.id IS NOT NULL AND v_r.decisao <> 'DESFEITA' THEN 'RESPONDIDA'
            WHEN v_v.encerrada_em IS NOT NULL AND v_e.status = 'AGUARDANDO_APROVACAO' THEN 'EM_REVISAO'
            WHEN v_v.encerrada_em IS NOT NULL THEN 'ENCERRADA'
            WHEN v_v.valido_ate IS NOT NULL AND v_v.valido_ate <= statement_timestamp() THEN 'VENCIDA'
            ELSE 'ABERTA'
        END;

        SELECT COALESCE(jsonb_agg(jsonb_build_object(
            'descricao', left(COALESCE(NULLIF(s->>'descricao', ''), NULLIF(s->>'nome', ''), 'Serviço'), 200),
            'valor', COALESCE((s->>'valor')::NUMERIC, 0),
            'pecas', COALESCE((
                SELECT jsonb_agg(jsonb_build_object(
                    'nome', left(COALESCE(p->>'nome', 'Peça'), 120),
                    'quantidade', COALESCE((p->>'quantidade')::INTEGER, 0),
                    'valorUnitario', COALESCE((p->>'valor_unitario')::NUMERIC, 0)
                ))
                FROM jsonb_array_elements(CASE WHEN jsonb_typeof(s->'pecas') = 'array' THEN s->'pecas' ELSE '[]'::JSONB END) p
            ), '[]'::JSONB)
        )), '[]'::JSONB)
        INTO v_servicos
        FROM jsonb_array_elements(CASE WHEN jsonb_typeof(v_v.snapshot->'servicos') = 'array'
                                       THEN v_v.snapshot->'servicos' ELSE '[]'::JSONB END) s;

        SELECT COALESCE(jsonb_agg(jsonb_build_object(
            'nome', left(COALESCE(p->>'nome', 'Peça'), 120),
            'quantidade', COALESCE((p->>'quantidade')::INTEGER, 0),
            'valorTotal', COALESCE((p->>'valorTotal')::NUMERIC, 0)
        )), '[]'::JSONB)
        INTO v_pecas
        FROM jsonb_array_elements(CASE WHEN jsonb_array_length(v_servicos) = 0 AND jsonb_typeof(v_v.snapshot->'pecas') = 'array'
                                       THEN v_v.snapshot->'pecas' ELSE '[]'::JSONB END) p;

        v_orcamento := jsonb_build_object(
            'versaoId', v_v.id,
            'versao', v_v.versao,
            'publicadaEm', v_v.criado_em,
            'valorTotal', v_v.valor_total,
            'validoAte', v_v.valido_ate,
            'estado', v_estado_orc,
            'servicos', v_servicos,
            'pecas', v_pecas,
            'janelaMinutos', v_janela,
            'aceiteOnline', v_aceite,
            'resposta', CASE WHEN v_r.id IS NULL THEN NULL ELSE jsonb_build_object(
                'id', v_r.id,
                'decisao', v_r.decisao,
                'origem', v_r.origem,
                'registradaEm', v_r.registrada_em,
                'janelaAte', v_r.registrada_em + make_interval(mins => v_janela),
                'contato', CASE WHEN v_r.origem = 'PORTAL_CLIENTE' THEN v_r.contato_nome END,
                'propria', v_r.contato_id IS NOT DISTINCT FROM v_s.s_contato_id AND v_r.origem = 'PORTAL_CLIENTE',
                'estado', public.autoos_portal_estado_resposta(v_r.origem, v_r.decisao, v_r.registrada_em,
                    v_r.aplicada_em, v_r.efetivacao_falhou_em,
                    v_v.encerrada_em IS NOT NULL AND v_r.aplicada_em IS NULL),
                'efetivadaEm', v_r.aplicada_em,
                'protocolo', 'R-' || v_r.id,
                'ordemCompra', v_r.ordem_compra
            ) END
        );
    END IF;

    SELECT COALESCE(jsonb_agg(jsonb_build_object(
        'id', so.id, 'tipo', so.tipo, 'criadoEm', so.criado_em, 'tratada', so.tratado_em IS NOT NULL,
        'contato', so.contato_nome, 'protocolo', 'S-' || so.id
    ) ORDER BY so.id DESC), '[]'::JSONB)
    INTO v_solicitacoes
    FROM (SELECT * FROM public.orcamento_solicitacoes
          WHERE equipamento_id = v_e.id AND empresa_id = v_e.empresa_id
          ORDER BY id DESC LIMIT 10) so;

    SELECT jsonb_build_object('nome', pc.nome_exibicao, 'whatsapp', pc.whatsapp, 'email', pc.email,
                              'telefone', pc.telefone, 'horario', pc.horario,
                              'endereco', pc.endereco, 'mapsUrl', pc.maps_url)
    INTO v_contato
    FROM public.portal_contato_empresa pc WHERE pc.empresa_id = v_e.empresa_id;

    -- Cliente: o mesmo nome da lista e o documento (só dígitos) que o próprio cliente usa para entrar.
    SELECT jsonb_build_object(
        'nome', COALESCE(NULLIF(btrim(cl.nome_fantasia), ''), NULLIF(btrim(cl.razao_social), ''), cl.nome),
        'documento', CASE
            WHEN public.autoos_documento_normalizado(cl.documento) ~ '^([0-9]{11}|[0-9A-Z]{12}[0-9]{2})$' THEN public.autoos_documento_normalizado(cl.documento)
            WHEN public.autoos_documento_normalizado(cl.cpf_cnpj) ~ '^([0-9]{11}|[0-9A-Z]{12}[0-9]{2})$' THEN public.autoos_documento_normalizado(cl.cpf_cnpj)
        END,
        'exigeOrdemCompra', COALESCE(cl.exige_ordem_compra, FALSE))
    INTO v_cliente
    FROM public.clientes cl WHERE cl.id = v_e.cliente_id AND cl.empresa_id = v_e.empresa_id;

    SELECT length(public.autoos_portal_digitos(c.telefone)) >= 10, btrim(COALESCE(c.email, '')) <> ''
    INTO v_tem_telefone, v_tem_email
    FROM public.cliente_contatos c WHERE c.id = v_s.s_contato_id AND c.empresa_id = v_s.s_empresa_id;

    -- Etapas com data conhecida. Fontes: cadastro (criado_em), verificações, 1ª versão publicada e as
    -- colunas de data do equipamento (texto legado). Etapa sem coluna própria (manutenção, peça) só
    -- aparece como a etapa atual, com a data da última mudança de status. Nada da auditoria interna.
    v_recebido := COALESCE(v_e.criado_em AT TIME ZONE 'UTC', public.autoos_portal_ts(v_e.data_entrada));
    SELECT min(ve.data_inicio) AT TIME ZONE 'UTC', max(ve.data_fim) AT TIME ZONE 'UTC'
    INTO v_ini_verif, v_fim_verif
    FROM public.verificacoes ve WHERE ve.equipamento_id = v_e.id AND ve.empresa_id = v_e.empresa_id;
    SELECT min(ov.criado_em) INTO v_publicado
    FROM public.orcamento_versoes ov WHERE ov.equipamento_id = v_e.id AND ov.empresa_id = v_e.empresa_id;

    SELECT COALESCE(jsonb_agg(jsonb_build_object('status', x.status, 'em', x.em) ORDER BY x.em, x.ord), '[]'::JSONB)
    INTO v_etapas
    FROM (
        SELECT t.status, t.ord,
               COALESCE(t.em, CASE WHEN v_e.status = t.status THEN v_e.status_alterado_em END) AS em
        FROM (VALUES
            ('RECEBIDO', 1, v_recebido),
            ('EM_VERIFICACAO', 2, v_ini_verif),
            ('VERIFICADO', 3, COALESCE(public.autoos_portal_ts(v_e.data_verificacao), v_fim_verif)),
            ('AGUARDANDO_APROVACAO', 4, v_publicado),
            ('APROVADO', 5, public.autoos_portal_ts(v_e.data_aprovacao)),
            ('REPROVADO', 5, public.autoos_portal_ts(v_e.data_reprovacao)),
            ('EM_MANUTENCAO', 6, NULL::TIMESTAMPTZ),
            ('AGUARDANDO_PECA', 7, NULL::TIMESTAMPTZ),
            ('PRONTO', 8, public.autoos_portal_ts(v_e.data_pronto)),
            ('ENTREGUE', 9, public.autoos_portal_ts(v_e.data_saida))
        ) AS t(status, ord, em)
    ) x
    -- Data anterior ao cadastro é dado legado errado: a etapa fica sem data (e some).
    WHERE x.em IS NOT NULL AND (x.status = 'RECEBIDO' OR v_recebido IS NULL OR x.em >= v_recebido);

    SELECT COALESCE(jsonb_agg(jsonb_build_object(
        'id', f.id, 'categoria', f.categoria, 'caminho', f.storage_path, 'largura', f.largura, 'altura', f.altura
    ) ORDER BY CASE f.categoria WHEN 'ENTRADA' THEN 1 WHEN 'VERIFICACAO' THEN 2 ELSE 3 END, f.ordem, f.id), '[]'::JSONB)
    INTO v_fotos
    FROM (SELECT i.* FROM public.equipamento_imagens i
          WHERE i.equipamento_id = v_e.id AND i.empresa_id = v_e.empresa_id
            AND NULLIF(btrim(i.storage_path), '') IS NOT NULL AND i.storage_path !~* '^data:'
          ORDER BY CASE i.categoria WHEN 'ENTRADA' THEN 1 WHEN 'VERIFICACAO' THEN 2 ELSE 3 END, i.ordem, i.id
          LIMIT 60) f;

    -- Tudo que o cliente fez neste orçamento, em todas as versões, do mais recente ao mais antigo.
    SELECT COALESCE(jsonb_agg(h.item ORDER BY h.em DESC, h.ord DESC, h.rid DESC), '[]'::JSONB)
    INTO v_historico
    FROM (
        SELECT u.* FROM (
            SELECT jsonb_build_object(
                       'tipo', 'RESPOSTA',
                       'subtipo', r.decisao,
                       'versao', ov.versao,
                       'valor', ov.valor_total,
                       'em', r.registrada_em,
                       'contato', CASE WHEN r.origem = 'PORTAL_CLIENTE' THEN r.contato_nome END,
                       'protocolo', 'R-' || r.id,
                       'mensagem', NULL,
                       'situacao', CASE
                           WHEN r.decisao = 'DESFEITA' THEN 'DESFEITA'
                           WHEN EXISTS (SELECT 1 FROM public.orcamento_respostas r2 WHERE r2.versao_id = r.versao_id AND r2.id > r.id)
                               THEN 'SUBSTITUIDA'
                           -- Versão antiga que a equipe já trocou por outra sem efetivar a resposta.
                           WHEN r.aplicada_em IS NULL AND EXISTS (SELECT 1 FROM public.orcamento_versoes ov2
                                WHERE ov2.equipamento_id = ov.equipamento_id AND ov2.empresa_id = ov.empresa_id AND ov2.versao > ov.versao)
                               THEN 'SUBSTITUIDA'
                           ELSE public.autoos_portal_estado_resposta(r.origem, r.decisao, r.registrada_em, r.aplicada_em,
                                r.efetivacao_falhou_em, ov.encerrada_em IS NOT NULL AND r.aplicada_em IS NULL)
                       END,
                       'ordemCompra', r.ordem_compra
                   ) AS item,
                   r.registrada_em AS em, 1 AS ord, r.id AS rid
            FROM public.orcamento_respostas r
            JOIN public.orcamento_versoes ov ON ov.id = r.versao_id AND ov.empresa_id = r.empresa_id
            WHERE r.equipamento_id = v_e.id AND r.empresa_id = v_e.empresa_id
            UNION ALL
            SELECT jsonb_build_object(
                       'tipo', 'SOLICITACAO',
                       'subtipo', so.tipo,
                       'versao', ov.versao,
                       'valor', ov.valor_total,
                       'em', so.criado_em,
                       'contato', so.contato_nome,
                       'protocolo', 'S-' || so.id,
                       'mensagem', left(so.mensagem, 500),
                       'situacao', CASE WHEN so.tratado_em IS NOT NULL THEN 'TRATADA' ELSE 'AGUARDANDO' END,
                       'ordemCompra', NULL
                   ),
                   so.criado_em, 2, so.id
            FROM public.orcamento_solicitacoes so
            JOIN public.orcamento_versoes ov ON ov.id = so.versao_id AND ov.empresa_id = so.empresa_id
            WHERE so.equipamento_id = v_e.id AND so.empresa_id = v_e.empresa_id
        ) u
        ORDER BY u.em DESC, u.ord DESC, u.rid DESC
        LIMIT 100
    ) h;

    RETURN jsonb_build_object(
        'id', v_e.id,
        'equipamento', COALESCE(NULLIF(public.autoos_portal_rotulo_equipamento(v_e.tipo, v_e.marca, v_e.modelo), ''), 'Equipamento'),
        'serie', left(v_e.serial_number, 60),
        'patrimonio', left(NULLIF(btrim(v_e.patrimonio), ''), 60),
        'status', v_e.status,
        'statusAlteradoEm', v_e.status_alterado_em,
        'entradaEm', v_e.criado_em,
        'cliente', v_cliente,
        'defeitoRelatado', left(NULLIF(btrim(v_e.defeito_relatado), ''), 1000),
        'valores', jsonb_build_object(
            'orcamento', v_e.valor_orcamento,
            'final', v_e.valor_final,
            'atual', COALESCE(v_e.valor_final, v_e.valor_orcamento)),
        'etapas', v_etapas,
        'fotos', v_fotos,
        'historico', v_historico,
        'orcamento', v_orcamento,
        'solicitacoes', v_solicitacoes,
        'contatoEmpresa', v_contato,
        'podeDecidir', v_s.s_acesso = 'DECIDIR',
        'verificacaoRecente', v_s.s_verificada_em > statement_timestamp() - make_interval(mins => v_config.reverificacao_minutos),
        'contato', v_s.s_contato_nome,
        'temTelefone', COALESCE(v_tem_telefone, FALSE),
        'temEmail', COALESCE(v_tem_email, FALSE)
    );
END;
$$;
