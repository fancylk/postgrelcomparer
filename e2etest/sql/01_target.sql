-- 目标库初始状态（落后于源库）：缺表、缺列、缺索引/约束/触发器、数据不一致、无主键表行数不同
SET client_min_messages = WARNING;

CREATE SCHEMA IF NOT EXISTS app;

-- 1) 主键表 + 后续会 ADD 列 email
CREATE TABLE public.parents (
    id int PRIMARY KEY,
    name text NOT NULL
);
INSERT INTO public.parents (id, name) VALUES
    (1, 'Alice-old'),
    (2, 'Bob'),
    (99, 'Zombie');

-- 2) 外键子表：无 CHECK，仅一行（源会改数据并加 CHECK）
CREATE TABLE public.children (
    id int PRIMARY KEY,
    parent_id int NOT NULL REFERENCES public.parents (id),
    note text
);
INSERT INTO public.children (id, parent_id, note) VALUES (1, 1, 'oldnote');

-- 3) 索引：目标无二级索引
CREATE TABLE public.idx_demo (
    id int PRIMARY KEY,
    tag text
);
INSERT INTO public.idx_demo (id, tag) VALUES (1, 'a'), (2, 'b');

-- 4) 无主键表：源会多一行重复 multiset (1,'r1')
CREATE TABLE public.no_pk (
    a int,
    b text
);
INSERT INTO public.no_pk (a, b) VALUES (1, 'r1'), (2, 'r2');

-- 触发器函数（与源一致；目标仅缺 TRIGGER 定义）
CREATE OR REPLACE FUNCTION public.trg_touch () RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

-- 5) 触发器表：目标无触发器
CREATE TABLE public.trg_demo (
    id int PRIMARY KEY,
    updated_at timestamptz DEFAULT now()
);
INSERT INTO public.trg_demo (id, updated_at) VALUES (1, now());

-- 6) serial：目标少一行
CREATE TABLE public.serial_t (
    id serial PRIMARY KEY,
    v text
);
INSERT INTO public.serial_t (v) VALUES ('x');

-- app.only_source 在目标不存在（源侧多余表；工具生成 DROP 以对齐目标）
