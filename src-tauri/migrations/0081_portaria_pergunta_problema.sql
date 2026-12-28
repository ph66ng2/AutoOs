-- Pergunta curta antes da passagem para os assuntos de suporte. Idempotente.

ALTER TABLE public.portaria_sessoes
    ADD COLUMN IF NOT EXISTS problema_descricao TEXT,
    ADD COLUMN IF NOT EXISTS problema_pedido_em TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS problema_prazo_em TIMESTAMPTZ;
ALTER TABLE public.portaria_sessoes DROP CONSTRAINT IF EXISTS chk_portaria_sessoes_estado;
ALTER TABLE public.portaria_sessoes ADD CONSTRAINT chk_portaria_sessoes_estado CHECK (estado IN (
    'NOVA','AGUARDANDO_FORMULARIO','AGUARDANDO_CONFIRMACAO','AGUARDANDO_ASSUNTO','AGUARDANDO_PROBLEMA',
    'ENCAMINHADA','EM_ATENDIMENTO_HUMANO','ENCERRADA','EXPIRADA'));
ALTER TABLE public.portaria_acoes DROP CONSTRAINT IF EXISTS chk_portaria_acoes_tipo;
ALTER TABLE public.portaria_acoes ADD CONSTRAINT chk_portaria_acoes_tipo CHECK (tipo IN (
    'SAUDACAO_FLOW','LEMBRETE','REENVIAR_FLOW','CONSULTAR_CNPJ','CONFIRMAR_EMPRESA',
    'REPETIR_CONFIRMACAO','MENU_ASSUNTO','REPETIR_MENU','PERGUNTA_PROBLEMA','PASSAGEM',
    'AVISO_FORA_HORARIO','CARTAO_CONTATO'));
CREATE OR REPLACE FUNCTION public.portaria_acao_vale_no_estado(p_tipo TEXT,p_estado TEXT)
RETURNS BOOLEAN LANGUAGE sql IMMUTABLE SET search_path=pg_catalog AS $$
 SELECT CASE WHEN p_tipo IN ('SAUDACAO_FLOW','LEMBRETE','REENVIAR_FLOW') THEN p_estado='AGUARDANDO_FORMULARIO'
 WHEN p_tipo IN ('CONSULTAR_CNPJ','CONFIRMAR_EMPRESA','REPETIR_CONFIRMACAO') THEN p_estado='AGUARDANDO_CONFIRMACAO'
 WHEN p_tipo IN ('MENU_ASSUNTO','REPETIR_MENU') THEN p_estado='AGUARDANDO_ASSUNTO'
 WHEN p_tipo='PERGUNTA_PROBLEMA' THEN p_estado='AGUARDANDO_PROBLEMA'
 WHEN p_tipo IN ('PASSAGEM','AVISO_FORA_HORARIO','CARTAO_CONTATO') THEN p_estado='ENCAMINHADA' ELSE FALSE END
$$;

-- Nova assinatura: a RPC antiga continua disponível durante a implantação gradual.
CREATE OR REPLACE FUNCTION public.portaria_registrar_botao_v2(
    p_phone_number_id TEXT, p_wamid TEXT, p_de TEXT, p_wa_user_id TEXT,
    p_id_botao TEXT, p_momento TIMESTAMPTZ)
RETURNS TABLE (resultado TEXT, sessao_id BIGINT, acao TEXT)
LANGUAGE plpgsql VOLATILE SECURITY DEFINER SET search_path = pg_catalog, public
AS $$
DECLARE v_cfg public.portaria_config%ROWTYPE; v_s public.portaria_sessoes%ROWTYPE; v_inserted TEXT;
        v_chave TEXT; v_sessao BIGINT;
        v_id TEXT := lower(btrim(COALESCE(p_id_botao,''))); v_codigo TEXT;
        v_momento TIMESTAMPTZ := LEAST(COALESCE(p_momento,statement_timestamp()),statement_timestamp());
BEGIN
    SELECT * INTO v_cfg FROM public.portaria_config WHERE phone_number_id=btrim(COALESCE(p_phone_number_id,''));
    IF NOT FOUND THEN RETURN QUERY SELECT 'NUMERO_DESCONHECIDO'::TEXT,NULL::BIGINT,NULL::TEXT; RETURN; END IF;
    v_chave:=public.portaria_chave(p_de,p_wa_user_id);
    PERFORM public.portaria_travar_conversa(v_cfg.empresa_id,v_chave);
    v_sessao:=public.portaria_sessao_aberta(v_cfg.empresa_id,v_chave);
    IF v_sessao IS NULL THEN
        RETURN QUERY SELECT * FROM public.portaria_registrar_botao(p_phone_number_id,p_wamid,p_de,p_wa_user_id,p_id_botao,p_momento);
        RETURN;
    END IF;
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id=v_sessao;
    IF FOUND AND v_s.estado='AGUARDANDO_ASSUNTO' AND v_id ~ '^assunto:[a-z]{1,20}$'
       AND v_cfg.ativa AND NOT v_cfg.modo_observacao THEN
        v_codigo:=upper(substr(v_id,9));
        IF EXISTS (SELECT 1 FROM public.portaria_assuntos WHERE empresa_id=v_cfg.empresa_id AND codigo=v_codigo AND ativo) THEN
            INSERT INTO public.portaria_eventos(wamid,empresa_id,sessao_id,telefone_chave,origem,tipo,momento)
              VALUES(btrim(COALESCE(p_wamid,'')),v_cfg.empresa_id,v_s.id,v_s.telefone_chave,'CLIENTE','botao',v_momento)
              ON CONFLICT(wamid) DO NOTHING RETURNING wamid INTO v_inserted;
            IF v_inserted IS NULL THEN RETURN QUERY SELECT 'DUPLICADO'::TEXT,v_s.id,NULL::TEXT; RETURN; END IF;
            IF v_codigo IN ('TECNICO','EQUIPAMENTOS') THEN
                UPDATE public.portaria_sessoes SET assunto_codigo=v_codigo, problema_descricao=NULL,
                  problema_pedido_em=statement_timestamp(), problema_prazo_em=statement_timestamp()+interval '30 minutes',
                  tentativas_invalidas=0, estado='AGUARDANDO_PROBLEMA', ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento), atualizado_em=statement_timestamp()
                  WHERE id=v_s.id;
                PERFORM public.portaria_cancelar_pendentes(v_s.id,'ASSUNTO_SUPORTE');
                PERFORM public.portaria_enfileirar(v_s.id,'PERGUNTA_PROBLEMA','{}'::jsonb);
                RETURN QUERY SELECT 'AGUARDANDO_PROBLEMA'::TEXT,v_s.id,'PERGUNTA_PROBLEMA'::TEXT; RETURN;
            END IF;
            UPDATE public.portaria_sessoes
              SET ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento), atualizado_em=statement_timestamp()
              WHERE id=v_s.id;
            RETURN QUERY SELECT 'ENCAMINHADA'::TEXT,v_s.id,public.portaria_encaminhar(v_s.id,v_codigo,v_momento); RETURN;
        END IF;
    ELSIF FOUND AND v_s.estado='AGUARDANDO_PROBLEMA' AND v_cfg.ativa AND NOT v_cfg.modo_observacao THEN
        INSERT INTO public.portaria_eventos(wamid,empresa_id,sessao_id,telefone_chave,origem,tipo,momento)
          VALUES(btrim(COALESCE(p_wamid,'')),v_cfg.empresa_id,v_s.id,v_s.telefone_chave,'CLIENTE','botao',v_momento)
          ON CONFLICT(wamid) DO NOTHING RETURNING wamid INTO v_inserted;
        IF v_inserted IS NULL THEN RETURN QUERY SELECT 'DUPLICADO'::TEXT,v_s.id,NULL::TEXT; RETURN; END IF;
        IF v_cfg.ativa AND NOT v_cfg.modo_observacao AND v_id ~ '^assunto:[a-z]{1,20}$' THEN
            v_codigo:=upper(substr(v_id,9));
            IF EXISTS (SELECT 1 FROM public.portaria_assuntos WHERE empresa_id=v_cfg.empresa_id AND codigo=v_codigo AND ativo) THEN
                IF v_codigo IN ('TECNICO','EQUIPAMENTOS') THEN
                    UPDATE public.portaria_sessoes SET assunto_codigo=v_codigo, tentativas_invalidas=0, problema_pedido_em=statement_timestamp(), problema_prazo_em=statement_timestamp()+interval '30 minutes', ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento) WHERE id=v_s.id;
                    PERFORM public.portaria_enfileirar(v_s.id,'PERGUNTA_PROBLEMA','{}'::jsonb);
                    RETURN QUERY SELECT 'AGUARDANDO_PROBLEMA'::TEXT,v_s.id,'PERGUNTA_PROBLEMA'::TEXT; RETURN;
                END IF;
                UPDATE public.portaria_sessoes
                  SET ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento), atualizado_em=statement_timestamp()
                  WHERE id=v_s.id;
                RETURN QUERY SELECT 'ENCAMINHADA'::TEXT,v_s.id,public.portaria_encaminhar(v_s.id,v_codigo,v_momento); RETURN;
            END IF;
        END IF;
        IF v_s.tentativas_invalidas=0 THEN
            UPDATE public.portaria_sessoes SET tentativas_invalidas=1, problema_pedido_em=statement_timestamp(),
              problema_prazo_em=statement_timestamp()+interval '30 minutes', ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento),
              atualizado_em=statement_timestamp() WHERE id=v_s.id;
            PERFORM public.portaria_enfileirar(v_s.id,'PERGUNTA_PROBLEMA','{"repetir":true}'::jsonb);
            RETURN QUERY SELECT 'REGISTRADA'::TEXT,v_s.id,'PERGUNTA_PROBLEMA'::TEXT; RETURN;
        END IF;
        UPDATE public.portaria_sessoes SET problema_prazo_em=NULL, ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento),
          marcacoes=CASE WHEN 'PROBLEMA_NAO_DESCRITO'=ANY(marcacoes) THEN marcacoes ELSE array_append(marcacoes,'PROBLEMA_NAO_DESCRITO') END
          WHERE id=v_s.id;
        RETURN QUERY SELECT 'ENCAMINHADA'::TEXT,v_s.id,public.portaria_encaminhar(v_s.id,v_s.assunto_codigo,v_momento,'PROBLEMA_NAO_DESCRITO'); RETURN;
    END IF;
    RETURN QUERY SELECT * FROM public.portaria_registrar_botao(p_phone_number_id,p_wamid,p_de,p_wa_user_id,p_id_botao,p_momento);
END $$;

CREATE OR REPLACE FUNCTION public.portaria_registrar_entrada_texto(
    p_phone_number_id TEXT,p_wamid TEXT,p_de TEXT,p_wa_user_id TEXT,p_nome_perfil TEXT,
    p_tipo TEXT,p_texto TEXT,p_momento TIMESTAMPTZ)
RETURNS TABLE (resultado TEXT,sessao_id BIGINT,acao TEXT)
LANGUAGE plpgsql VOLATILE SECURITY DEFINER SET search_path=pg_catalog,public
AS $$
DECLARE v_cfg public.portaria_config%ROWTYPE; v_s public.portaria_sessoes%ROWTYPE;
        v_chave TEXT:=public.portaria_chave(p_de,p_wa_user_id); v_momento TIMESTAMPTZ:=LEAST(COALESCE(p_momento,statement_timestamp()),statement_timestamp());
        v_texto TEXT:=left(btrim(COALESCE(p_texto,'')),1000); v_wamid TEXT:=btrim(COALESCE(p_wamid,''));
        v_sessao BIGINT;
BEGIN
    SELECT * INTO v_cfg FROM public.portaria_config WHERE phone_number_id=btrim(COALESCE(p_phone_number_id,''));
    IF NOT FOUND THEN RETURN QUERY SELECT 'NUMERO_DESCONHECIDO'::TEXT,NULL::BIGINT,NULL::TEXT; RETURN; END IF;
    PERFORM public.portaria_travar_conversa(v_cfg.empresa_id,v_chave);
    v_sessao:=public.portaria_sessao_aberta(v_cfg.empresa_id,v_chave);
    IF v_sessao IS NULL THEN
        RETURN QUERY SELECT * FROM public.portaria_registrar_entrada(p_phone_number_id,p_wamid,p_de,p_wa_user_id,p_nome_perfil,p_tipo,p_momento);
        RETURN;
    END IF;
    SELECT * INTO v_s FROM public.portaria_sessoes WHERE id=v_sessao;
    -- Preserve the current provisional-echo buffer only when a team echo temporarily hid
    -- AGUARDANDO_PROBLEMA. A normal in-flight question is not a reason to buffer the answer.
    IF v_s.estado='EM_ATENDIMENTO_HUMANO' AND v_s.estado_antes_eco='AGUARDANDO_PROBLEMA'
       AND EXISTS (SELECT 1 FROM public.portaria_acoes a JOIN public.portaria_sessoes sa ON sa.id=a.sessao_id
                   WHERE a.estado='ENVIANDO'
                     AND (a.sessao_id=v_sessao OR (sa.empresa_id=v_cfg.empresa_id AND sa.telefone_chave=v_chave
                          AND v_s.estado_antes_eco IS NOT NULL))) THEN
        INSERT INTO public.portaria_eventos(wamid,empresa_id,sessao_id,telefone_chave,origem,tipo,momento)
          VALUES(v_wamid,v_cfg.empresa_id,v_sessao,v_chave,'CLIENTE',lower(COALESCE(p_tipo,'outro')),v_momento)
          ON CONFLICT(wamid) DO NOTHING;
        IF NOT FOUND THEN RETURN QUERY SELECT 'DUPLICADO'::TEXT,v_sessao,NULL::TEXT; RETURN; END IF;
        UPDATE public.portaria_sessoes SET ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento),
          atualizado_em=statement_timestamp() WHERE id=v_sessao;
        UPDATE public.portaria_eventos SET sessao_id=v_sessao WHERE wamid=v_wamid;
        INSERT INTO public.portaria_entradas_pendentes_eco(wamid,empresa_id,sessao_id,phone_number_id,de,wa_user_id,tipo,argumento,momento)
          VALUES(v_wamid,v_cfg.empresa_id,v_sessao,btrim(p_phone_number_id),p_de,p_wa_user_id,'entrada',
            jsonb_build_object('nome_perfil',p_nome_perfil,'tipo',p_tipo,'texto',v_texto),v_momento)
          ON CONFLICT(wamid) DO NOTHING;
        RETURN QUERY SELECT 'HUMANO'::TEXT,v_sessao,NULL::TEXT; RETURN;
    END IF;
    IF v_s.estado='AGUARDANDO_PROBLEMA' AND v_cfg.ativa AND NOT v_cfg.modo_observacao THEN
        INSERT INTO public.portaria_eventos(wamid,empresa_id,sessao_id,telefone_chave,origem,tipo,momento)
          VALUES(v_wamid,v_cfg.empresa_id,v_s.id,v_chave,'CLIENTE',lower(COALESCE(p_tipo,'outro')),v_momento)
          ON CONFLICT(wamid) DO NOTHING;
        IF NOT FOUND THEN RETURN QUERY SELECT 'DUPLICADO'::TEXT,v_s.id,NULL::TEXT; RETURN; END IF;
        IF lower(COALESCE(p_tipo,''))='text' AND v_texto<>'' THEN
            UPDATE public.portaria_sessoes SET problema_descricao=v_texto,problema_prazo_em=NULL,tentativas_invalidas=0,
              ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento),
              atualizado_em=statement_timestamp() WHERE id=v_s.id;
            RETURN QUERY SELECT 'ENCAMINHADA'::TEXT,v_s.id,public.portaria_encaminhar(v_s.id,v_s.assunto_codigo,v_momento); RETURN;
        END IF;
        IF v_s.tentativas_invalidas=0 THEN
            UPDATE public.portaria_sessoes SET tentativas_invalidas=1,problema_pedido_em=statement_timestamp(),
              problema_prazo_em=statement_timestamp()+interval '30 minutes', ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento),
              atualizado_em=statement_timestamp() WHERE id=v_s.id;
            PERFORM public.portaria_enfileirar(v_s.id,'PERGUNTA_PROBLEMA','{"repetir":true}'::jsonb);
            RETURN QUERY SELECT 'REGISTRADA'::TEXT,v_s.id,'PERGUNTA_PROBLEMA'::TEXT; RETURN;
        END IF;
        UPDATE public.portaria_sessoes SET problema_descricao=NULL,problema_prazo_em=NULL,ultima_entrada_em=GREATEST(ultima_entrada_em,v_momento),
          marcacoes=CASE WHEN 'PROBLEMA_NAO_DESCRITO'=ANY(marcacoes) THEN marcacoes ELSE array_append(marcacoes,'PROBLEMA_NAO_DESCRITO') END
          WHERE id=v_s.id;
        RETURN QUERY SELECT 'ENCAMINHADA'::TEXT,v_s.id,public.portaria_encaminhar(v_s.id,v_s.assunto_codigo,v_momento,'PROBLEMA_NAO_DESCRITO'); RETURN;
    END IF;
    RETURN QUERY SELECT * FROM public.portaria_registrar_entrada(p_phone_number_id,p_wamid,p_de,p_wa_user_id,p_nome_perfil,p_tipo,p_momento);
END $$;

-- O buffer temporário para ecos conserva a mesma descrição ao reprocessar a entrada.
CREATE OR REPLACE FUNCTION public.portaria_reprocessar_entradas_eco(p_sessao BIGINT)
RETURNS VOID LANGUAGE plpgsql VOLATILE SECURITY DEFINER SET search_path=pg_catalog,public AS $$
DECLARE v_p public.portaria_entradas_pendentes_eco%ROWTYPE;
BEGIN
  FOR v_p IN SELECT * FROM public.portaria_entradas_pendentes_eco WHERE sessao_id=p_sessao ORDER BY recebido_em,wamid FOR UPDATE LOOP
    DELETE FROM public.portaria_eventos WHERE wamid=v_p.wamid;
    DELETE FROM public.portaria_entradas_pendentes_eco WHERE wamid=v_p.wamid;
    IF v_p.tipo='flow' THEN
      PERFORM * FROM public.portaria_registrar_resposta_flow_interno(v_p.phone_number_id,v_p.wamid,v_p.de,v_p.wa_user_id,v_p.flow_token_hash,v_p.argumento->'resposta',v_p.momento,TRUE);
    ELSIF v_p.tipo='botao' THEN
      PERFORM * FROM public.portaria_registrar_botao_v2(v_p.phone_number_id,v_p.wamid,v_p.de,v_p.wa_user_id,v_p.argumento->>'id_botao',v_p.momento);
    ELSE
      PERFORM * FROM public.portaria_registrar_entrada_texto(v_p.phone_number_id,v_p.wamid,v_p.de,v_p.wa_user_id,v_p.argumento->>'nome_perfil',v_p.argumento->>'tipo',v_p.argumento->>'texto',v_p.momento);
    END IF;
  END LOOP;
END $$;

-- Chamado pelo motor em toda rodada: prazo curto de 30 min, sem job separado.
CREATE OR REPLACE FUNCTION public.portaria_encaminhar_problemas_expirados()
RETURNS INTEGER LANGUAGE plpgsql VOLATILE SECURITY DEFINER SET search_path=pg_catalog,public AS $$
DECLARE r RECORD; v_session public.portaria_sessoes%ROWTYPE; n INTEGER:=0;
BEGIN
  FOR r IN SELECT s.id,s.empresa_id,s.telefone_chave FROM public.portaria_sessoes s
    JOIN public.portaria_config c ON c.empresa_id=s.empresa_id
    WHERE s.estado='AGUARDANDO_PROBLEMA' AND s.problema_prazo_em<=statement_timestamp()
      AND GREATEST(s.ultima_entrada_em,COALESCE(s.ultimo_humano_em,s.ultima_entrada_em))
        >= statement_timestamp()-make_interval(hours=>c.sessao_expira_horas)
    ORDER BY s.problema_prazo_em
  LOOP
    IF NOT public.portaria_tentar_travar_conversa(r.empresa_id,r.telefone_chave) THEN CONTINUE; END IF;
    SELECT ps.* INTO v_session FROM public.portaria_sessoes ps
      JOIN public.portaria_config cfg ON cfg.empresa_id=ps.empresa_id
      WHERE ps.id=r.id AND ps.estado='AGUARDANDO_PROBLEMA' AND ps.problema_prazo_em<=statement_timestamp()
        AND cfg.ativa AND NOT cfg.modo_observacao
        AND GREATEST(ps.ultima_entrada_em,COALESCE(ps.ultimo_humano_em,ps.ultima_entrada_em))
          >= statement_timestamp()-make_interval(hours=>cfg.sessao_expira_horas)
      FOR UPDATE OF ps SKIP LOCKED;
    IF NOT FOUND THEN CONTINUE; END IF;
    UPDATE public.portaria_sessoes SET marcacoes=CASE WHEN 'PROBLEMA_NAO_DESCRITO'=ANY(marcacoes) THEN marcacoes ELSE array_append(marcacoes,'PROBLEMA_NAO_DESCRITO') END,
      problema_prazo_em=NULL WHERE id=v_session.id;
    PERFORM public.portaria_encaminhar(v_session.id,v_session.assunto_codigo,statement_timestamp(),'PROBLEMA_NAO_DESCRITO'); n:=n+1;
  END LOOP; RETURN n;
END $$;

REVOKE ALL ON FUNCTION public.portaria_registrar_botao_v2(TEXT,TEXT,TEXT,TEXT,TEXT,TIMESTAMPTZ) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.portaria_registrar_entrada_texto(TEXT,TEXT,TEXT,TEXT,TEXT,TEXT,TEXT,TIMESTAMPTZ) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.portaria_encaminhar_problemas_expirados() FROM PUBLIC;
DO $$ DECLARE role_name TEXT; BEGIN
  FOREACH role_name IN ARRAY ARRAY['anon','authenticated','service_role'] LOOP
    IF EXISTS(SELECT 1 FROM pg_roles WHERE rolname=role_name) THEN
      EXECUTE format('REVOKE ALL ON FUNCTION public.portaria_registrar_botao_v2(TEXT,TEXT,TEXT,TEXT,TEXT,TIMESTAMPTZ) FROM %I',role_name);
      EXECUTE format('REVOKE ALL ON FUNCTION public.portaria_registrar_entrada_texto(TEXT,TEXT,TEXT,TEXT,TEXT,TEXT,TEXT,TIMESTAMPTZ) FROM %I',role_name);
      EXECUTE format('REVOKE ALL ON FUNCTION public.portaria_encaminhar_problemas_expirados() FROM %I',role_name);
    END IF;
  END LOOP;
  IF EXISTS(SELECT 1 FROM pg_roles WHERE rolname='service_role') THEN
    EXECUTE 'GRANT EXECUTE ON FUNCTION public.portaria_registrar_botao_v2(TEXT,TEXT,TEXT,TEXT,TEXT,TIMESTAMPTZ) TO service_role';
    EXECUTE 'GRANT EXECUTE ON FUNCTION public.portaria_registrar_entrada_texto(TEXT,TEXT,TEXT,TEXT,TEXT,TEXT,TEXT,TIMESTAMPTZ) TO service_role';
    EXECUTE 'GRANT EXECUTE ON FUNCTION public.portaria_encaminhar_problemas_expirados() TO service_role';
  END IF;
END $$;
