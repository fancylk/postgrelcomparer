-- 表名筛选 E2E：目标库初始状态
SET client_min_messages = WARNING;

DROP TABLE IF EXISTS public.filter_skip_dml CASCADE;
DROP TABLE IF EXISTS public.filter_skip_ddl CASCADE;
DROP TABLE IF EXISTS public.filter_schema_only CASCADE;
DROP TABLE IF EXISTS public.filter_sync CASCADE;

-- 结构与数据均应对齐
CREATE TABLE public.filter_sync (
    id int PRIMARY KEY,
    v text
);
INSERT INTO public.filter_sync (id, v) VALUES (1, 't');

-- 仅结构应对齐（数据对比排除）
CREATE TABLE public.filter_schema_only (
    id int PRIMARY KEY
);
INSERT INTO public.filter_schema_only (id) VALUES (1);

-- 结构对比排除；数据应对齐（仅用共有列）
CREATE TABLE public.filter_skip_ddl (
    id int PRIMARY KEY,
    v text
);
INSERT INTO public.filter_skip_ddl (id, v) VALUES (1, 'target');

-- 结构应对齐；数据对比排除（目标保留 'target'）
CREATE TABLE public.filter_skip_dml (
    id int PRIMARY KEY,
    v text
);
INSERT INTO public.filter_skip_dml (id, v) VALUES (1, 'target');
