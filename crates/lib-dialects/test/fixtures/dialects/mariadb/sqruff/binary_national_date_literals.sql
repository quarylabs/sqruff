SELECT v BETWEEN BINARY 'a' AND BINARY 'z' FROM t;

SELECT * FROM t WHERE v NOT BETWEEN BINARY w AND 'z';

SELECT * FROM t WHERE v = N'a' 'b';

SELECT * FROM t WHERE v = n'a' "b" 'c' AND w = 1;

SELECT * FROM t WHERE d = DATE "2020-01-01";

SELECT * FROM t WHERE d = DATE '2020-01-' '01';

SELECT * FROM t WHERE d = TIMESTAMP "2020-01-01 " '10:00' OR d = TIME "10:00";

SELECT DATE "2020-01-01", N'a' 'b' FROM t;

-- One string after a date in a select list is an alias.
SELECT DATE '2020-01-01' 'x', DATE "2020-01-01" "y" FROM t;

SELECT foo 'x', N 'y' FROM t;
