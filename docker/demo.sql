CREATE TABLE person (id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE knows (src INTEGER, dst INTEGER);
INSERT INTO person VALUES (1, 'Alice'), (2, 'Bob'), (3, 'Carol'), (4, 'Dave');
INSERT INTO knows VALUES (1, 2), (2, 3), (3, 4);
SELECT pgq_create_graph('
  CREATE PROPERTY GRAPH social
    VERTEX TABLES (person LABEL Person)
    EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id)
                       DESTINATION KEY (dst) REFERENCES person (id)
                       LABEL Knows)');
