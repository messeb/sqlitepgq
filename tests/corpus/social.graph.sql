CREATE PROPERTY GRAPH snb
VERTEX TABLES (
  Person
)
EDGE TABLES (
  Person_knows_person
    SOURCE KEY ( person1id ) REFERENCES Person ( id )
    DESTINATION KEY ( person2id ) REFERENCES Person ( id )
    LABEL Knows
)
