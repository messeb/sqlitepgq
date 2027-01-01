-- Weighted road graph for cheapest-path / path-mode tests (hand-made).
-- Ties: A-B-C-D (3 hops, cost 3) vs A-E-D (2 hops, cost 3); A-D direct (1 hop, cost 10).
-- Zero weight D->F, cycle D<->F, self-loop B->B, parallel C->G (5 and 2), cycle G->H->I->G,
-- cheap-but-long A-J-K-L (cost 12) vs direct A->L (cost 20), L->A closes a big cycle. M is isolated.
CREATE TABLE City (id BIGINT PRIMARY KEY, name VARCHAR);
CREATE TABLE Road (src BIGINT, dst BIGINT, w DOUBLE, toll INTEGER);
INSERT INTO City VALUES (1,'A'),(2,'B'),(3,'C'),(4,'D'),(5,'E'),(6,'F'),(7,'G'),(8,'H'),(9,'I'),(10,'J'),(11,'K'),(12,'L'),(13,'M');
INSERT INTO Road VALUES
 (1,2,1.0,0),(2,3,1.0,0),(3,4,1.0,1),
 (1,4,10.0,0),
 (1,5,2.0,1),(5,4,1.0,0),
 (4,6,0.0,0),(6,4,2.0,0),
 (2,2,1.0,0),
 (3,7,5.0,0),(3,7,2.0,3),
 (7,8,1.5,0),(8,9,2.5,0),(9,7,1.0,0),
 (1,10,4.0,0),(10,11,4.0,0),(11,12,4.0,0),(1,12,20.0,0),
 (12,1,1.0,0);
