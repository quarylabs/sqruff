CREATE POLICY mask_address
ON CATALOG prep_prod
COLUMN MASK mask_pii
TO `account users` EXCEPT `admins`
FOR TABLES
MATCH COLUMNS has_tag_value('pii', 'address') AS address_col
ON COLUMN address_col
USING COLUMNS (4);

CREATE OR REPLACE POLICY rls_policy
ON CATALOG main
COMMENT 'Filter rows by region'
ROW FILTER main.security.region_filter
TO `account users`
EXCEPT admins
FOR TABLES
WHEN has_tag('region')
MATCH COLUMNS has_tag('region') AS reg_col
USING COLUMNS (reg_col);

CREATE POLICY multi_match_policy
ON SCHEMA main.sales
COLUMN MASK main.security.mask_val
TO `analysts`, `data_engineers`
FOR TABLES
MATCH COLUMNS has_tag_value('pii', 'email') AS col1, 
    has_tag_value('pii', 'phone') AS col2
ON COLUMN col1
USING COLUMNS (col1, col2);
