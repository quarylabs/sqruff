CREATE TYPE leftarg AS INTEGER;

CREATE TABLE t (x leftarg);

SELECT CAST(1 AS leftarg);

SELECT 1::leftarg, 1::main.leftarg;
