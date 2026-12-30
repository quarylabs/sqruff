CREATE TABLE t (a UInt64, b DateTime64(3),) ENGINE = MergeTree ORDER BY a;
CREATE TEMPORARY TABLE tmp (x UInt8,);

SELECT (1, 2,), (a,), (a, b,).1
FROM t
WHERE a IN (1, 2,);
