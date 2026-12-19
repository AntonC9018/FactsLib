# Guide

Every v1 feature, from the basics to the advanced parts. Each chapter builds on the ones before it.

**Nothing here is built yet.** The guide describes how v1 will work and serves as its spec. The
tables that show saved data are simplified, so their column names are only examples.

Basics:

1. [Overview](01-overview.md): the whole idea in one small program
2. [Facts](02-facts.md): describing and recording data
3. [Rules and jobs](03-rules-and-jobs.md): saying what is made from what
4. [Running](04-running.md): executing jobs, failures and crashes
5. [Staleness](05-staleness.md): how the engine knows what to run again

Reading more than one fact:

6. [Lookups](06-lookups.md): finding another fact
7. [Set lookups and blocking conditions](07-set-lookups.md): finding many, and waiting for them
8. [Removal](08-removal.md): what happens when something goes away

Files:

9. [Files](09-files.md): files as inputs and outputs
10. [Publishing](10-publishing.md): a folder for the user

Working with the results:

11. [Queries](11-queries.md): current facts, jobs, history and where a fact came from
12. [Corrections and reruns](12-corrections.md): entering facts by hand
13. [Running part of the work](13-running-part-of-the-work.md): closures, options and progress

Advanced:

14. [Collisions](14-collisions.md): several jobs that output the same fact
15. [Computed properties](15-computed-properties.md): searching by a calculated value
16. [Partitions](16-partitions.md): separate sets of facts, such as one for each year
17. [Changing the declarations](17-changing-declarations.md): versions and migration
18. [Damaged data](18-damaged-data.md): what is checked and how it recovers
19. [Storage](19-storage.md): the SQLite tables
20. [Declaring by hand](20-declaring-by-hand.md): without the generator, or without classes
21. [The C interface](21-c-interface.md): errors, handles and memory

Words such as *fact*, *job* and *stale* have exact meanings, given in the
[glossary](../../GLOSSARY.md). The reasons behind the design are in the [ADRs](../adr), and the C
functions in [facts.h](../api/facts.h).
