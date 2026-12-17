-- 0077: notas fiscais, segunda parte (ver docs/NOTAS_FISCAIS.md).
--
-- 1. Tipo NFC-e (modelo 65). Até aqui o XML de NFC-e entrava como NF-e; agora o tipo fica
--    guardado e aparece na lista. Nenhuma linha existente muda: as notas já gravadas como `NFE`
--    continuam `NFE` (o modelo não foi guardado na 0076; quem quiser corrige pela edição).
-- 2. `campos_do_xml`: quais campos da nota vieram do XML atual. Ao trocar ou acrescentar o XML,
--    só esses (e os vazios) recebem o valor do XML novo; o que foi digitado ou editado à mão
--    fica. Editar um campo na tela tira o campo da lista. O tipo não entra: ele sempre segue o
--    XML reconhecido.
-- 3. Chave da NFS-e do Padrão Nacional (o que Salvador usa) em `chave_acesso`: 50 posições, com
--    letras (a NFS-e real da BMI termina em "70000IXON8"; o CNPJ alfanumérico também cabe).
--    Os 44 dígitos continuam valendo para qualquer tipo, então nenhuma linha existente é recusada;
--    a mesma unicidade por empresa (`ux_notas_fiscais_chave`) vale para as duas.
--
-- Os arquivos continuam só no Storage: esta migration não guarda bytes.

ALTER TABLE public.notas_fiscais DROP CONSTRAINT IF EXISTS ck_notas_fiscais_tipo;
ALTER TABLE public.notas_fiscais ADD CONSTRAINT ck_notas_fiscais_tipo
    CHECK (tipo_documento IN ('NFE', 'NFCE', 'NFSE', 'OUTRO'));

ALTER TABLE public.notas_fiscais
    ADD COLUMN IF NOT EXISTS campos_do_xml TEXT[] NOT NULL DEFAULT '{}';

ALTER TABLE public.notas_fiscais DROP CONSTRAINT IF EXISTS ck_notas_fiscais_campos_do_xml;
ALTER TABLE public.notas_fiscais ADD CONSTRAINT ck_notas_fiscais_campos_do_xml CHECK (
    campos_do_xml <@ ARRAY[
        'numero', 'serie', 'chave_acesso', 'valor_total', 'data_emissao', 'emitente_nome',
        'emitente_documento'
    ]::TEXT[]
);

-- Mesma estrutura de `chave_nfse_valida` (commands/notas_fiscais_xml.rs): município (7) · ambiente
-- (1) · tipo de inscrição (1) · CNPJ/CPF (14) · número (13) · ano e mês (4) · código e DV (10).
ALTER TABLE public.notas_fiscais DROP CONSTRAINT IF EXISTS ck_notas_fiscais_chave;
ALTER TABLE public.notas_fiscais ADD CONSTRAINT ck_notas_fiscais_chave CHECK (
    chave_acesso IS NULL
    OR chave_acesso ~ '^[0-9]{44}$'
    OR (tipo_documento = 'NFSE'
        AND chave_acesso ~ '^[0-9]{9}[0-9A-Z]{14}[0-9]{17}[0-9A-Z]{10}$')
);
