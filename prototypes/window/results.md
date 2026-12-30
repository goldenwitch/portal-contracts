# What run.sh gave

20 Mbit/s, 20 ms each way; every copy is read

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 256 | 1353 | 1915 | 3014 | 2.23 |
| Portal as it is | `precede` today, 32 MiB | 177 | 278 | 2466 | 3159 | 2.26 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 176 | 284 | 2204 | 2393 | 2.24 |
| Portal as it is | transport priorities, 16 MiB | 259 | 1473 | 1060 | 2726 | 2.14 |
| Portal as it is | room for everything | 192 | 1241 | 1779 | 4778 | 2.21 |
| Portal as it is | room, copies in the background | 185 | 1408 | 643 | 11701 | 2.02 |
| QUIC's send window raised | nothing, 16 MiB | 264 | 304 | 2517 | 2876 | 2.26 |
| QUIC's send window raised | `precede` today, 32 MiB | 254 | 305 | 2458 | 2476 | 2.25 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 183 | 305 | 2457 | 2484 | 2.25 |
| QUIC's send window raised | transport priorities, 16 MiB | 257 | 2180 | 810 | 8905 | 2.05 |
| QUIC's send window raised | room for everything | 174 | 194 | 2457 | 2476 | 2.26 |
| QUIC's send window raised | room, copies in the background | 171 | 284 | 259 | 371 | 1.14 |

20 Mbit/s, 20 ms each way; every copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 198 | 1544 | 1920 | 3313 | 2.23 |
| Portal as it is | `precede` today, 32 MiB | 184 | 638 | 2473 | 2935 | 2.26 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 181 | 305 | 2214 | 6685 | 2.25 |
| Portal as it is | transport priorities, 16 MiB | 194 | 2287 | 953 | 7043 | 2.28 |
| Portal as it is | room for everything | 257 | 1403 | 1768 | 2002 | 2.21 |
| Portal as it is | room, copies in the background | 172 | 389 | 679 | 12099 | 2.02 |
| QUIC's send window raised | nothing, 16 MiB | 255 | 479 | 2556 | 2893 | 2.26 |
| QUIC's send window raised | `precede` today, 32 MiB | 189 | 350 | 2458 | 2476 | 2.25 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 176 | 236 | 2458 | 2476 | 2.25 |
| QUIC's send window raised | transport priorities, 16 MiB | 194 | 3761 | 711 | 4467 | 2.03 |
| QUIC's send window raised | room for everything | 174 | 194 | 2458 | 2475 | 2.26 |
| QUIC's send window raised | room, copies in the background | 164 | 184 | 259 | 371 | 1.14 |

20 Mbit/s, 20 ms each way; no copy is read

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | never | never | none | none | 0.00 |
| Portal as it is | `precede` today, 32 MiB | 140 | 175 | 178 | 220 | 0.00 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | never | never | none | none | 0.00 |
| Portal as it is | transport priorities, 16 MiB | never | never | none | none | 0.00 |
| Portal as it is | room for everything | 139 | 179 | 178 | 220 | 0.00 |
| Portal as it is | room, copies in the background | 142 | 183 | 178 | 220 | 0.00 |
| QUIC's send window raised | nothing, 16 MiB | never | never | none | none | 0.00 |
| QUIC's send window raised | `precede` today, 32 MiB | 136 | 251 | 178 | 245 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 84 | 92 | 625 | 625 | 0.00 |
| QUIC's send window raised | transport priorities, 16 MiB | never | never | none | none | 0.00 |
| QUIC's send window raised | room for everything | 152 | 190 | 178 | 220 | 0.00 |
| QUIC's send window raised | room, copies in the background | 151 | 190 | 178 | 220 | 0.00 |

20 Mbit/s, 20 ms each way; no copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | never | never | none | none | 0.00 |
| Portal as it is | `precede` today, 32 MiB | never | never | 178 | 178 | 0.00 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | never | never | 625 | 625 | 0.00 |
| Portal as it is | transport priorities, 16 MiB | never | never | none | none | 0.00 |
| Portal as it is | room for everything | 144 | 192 | 178 | 220 | 0.00 |
| Portal as it is | room, copies in the background | 136 | 184 | 178 | 220 | 0.00 |
| QUIC's send window raised | nothing, 16 MiB | never | never | none | none | 0.00 |
| QUIC's send window raised | `precede` today, 32 MiB | never | never | 178 | 178 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | never | never | 202 | 202 | 0.00 |
| QUIC's send window raised | transport priorities, 16 MiB | never | never | none | none | 0.00 |
| QUIC's send window raised | room for everything | 133 | 178 | 178 | 220 | 0.00 |
| QUIC's send window raised | room, copies in the background | 143 | 227 | 178 | 220 | 0.00 |

20 Mbit/s, 20 ms each way; by how many copies run

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | room for everything, 1 copy | 171 | 286 | 396 | 535 | 1.57 |
| Portal as it is | room for everything, 4 copies | 173 | 291 | 809 | 959 | 1.98 |
| Portal as it is | room, copies in the background, 1 copy | 170 | 284 | 259 | 371 | 1.14 |
| Portal as it is | room, copies in the background, 4 copies | 171 | 285 | 259 | 371 | 1.14 |
| QUIC's send window raised | room for everything, 1 copy | 165 | 185 | 397 | 418 | 1.57 |
| QUIC's send window raised | room for everything, 4 copies | 167 | 187 | 811 | 832 | 1.98 |
| QUIC's send window raised | room, copies in the background, 1 copy | 164 | 185 | 259 | 370 | 1.14 |
| QUIC's send window raised | room, copies in the background, 4 copies | 171 | 284 | 259 | 371 | 1.14 |

100 Mbit/s, 40 ms each way, 2% lost; every copy is read

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 813 | 7014 | 34933 | 34988 | 0.15 |
| Portal as it is | `precede` today, 32 MiB | 731 | never | 35400 | 36937 | 0.15 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 742 | 2644 | 35708 | 36530 | 0.15 |
| Portal as it is | transport priorities, 16 MiB | 813 | 4257 | 5849 | 10421 | 0.11 |
| Portal as it is | room for everything | 763 | 3351 | 32937 | 33593 | 0.15 |
| Portal as it is | room, copies in the background | 454 | never | 5632 | 9153 | 0.10 |
| QUIC's send window raised | nothing, 16 MiB | 573 | 2315 | 35990 | 37339 | 0.15 |
| QUIC's send window raised | `precede` today, 32 MiB | 496 | 1141 | 33529 | 35907 | 0.15 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 403 | 1469 | 35307 | 36212 | 0.15 |
| QUIC's send window raised | transport priorities, 16 MiB | 1772 | 5111 | 2815 | 4839 | 0.04 |
| QUIC's send window raised | room for everything | 485 | 840 | 35465 | 36235 | 0.15 |
| QUIC's send window raised | room, copies in the background | 213 | 676 | 2050 | 2948 | 0.01 |

100 Mbit/s, 40 ms each way, 2% lost; every copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 731 | 2535 | 34454 | 34959 | 0.15 |
| Portal as it is | `precede` today, 32 MiB | 923 | never | 34497 | 34863 | 0.15 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 719 | never | 32113 | 35041 | 0.15 |
| Portal as it is | transport priorities, 16 MiB | 922 | never | 6144 | 11285 | 0.10 |
| Portal as it is | room for everything | 649 | 1880 | 32260 | 35795 | 0.16 |
| Portal as it is | room, copies in the background | 404 | 7273 | 4732 | 10461 | 0.09 |
| QUIC's send window raised | nothing, 16 MiB | 574 | 1849 | 34635 | 36041 | 0.14 |
| QUIC's send window raised | `precede` today, 32 MiB | 402 | 2072 | 35208 | 35546 | 0.15 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 485 | never | 30014 | 30014 | 0.14 |
| QUIC's send window raised | transport priorities, 16 MiB | 1598 | 5156 | 2667 | 5028 | 0.04 |
| QUIC's send window raised | room for everything | 485 | 895 | 36437 | 36437 | 0.15 |
| QUIC's send window raised | room, copies in the background | 215 | 403 | 2051 | 3054 | 0.01 |

100 Mbit/s, 40 ms each way, 2% lost; no copy is read

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 2200 | never | 34178 | 36490 | 0.00 |
| Portal as it is | `precede` today, 32 MiB | 403 | 942 | 32158 | 34891 | 0.00 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 485 | never | 35736 | 37787 | 0.00 |
| Portal as it is | transport priorities, 16 MiB | never | never | none | none | 0.00 |
| Portal as it is | room for everything | 485 | 1693 | 36107 | 36107 | 0.00 |
| Portal as it is | room, copies in the background | 403 | 5405 | 4562 | 6186 | 0.00 |
| QUIC's send window raised | nothing, 16 MiB | never | never | 33563 | 33563 | 0.00 |
| QUIC's send window raised | `precede` today, 32 MiB | 347 | 649 | 36518 | 37543 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 403 | never | 35766 | 36608 | 0.00 |
| QUIC's send window raised | transport priorities, 16 MiB | never | never | none | none | 0.00 |
| QUIC's send window raised | room for everything | 322 | 742 | 32105 | 34225 | 0.00 |
| QUIC's send window raised | room, copies in the background | 239 | 593 | 2240 | 2852 | 0.00 |

100 Mbit/s, 40 ms each way, 2% lost; no copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 2395 | never | 34045 | 35147 | 0.00 |
| Portal as it is | `precede` today, 32 MiB | 403 | never | 35726 | 36016 | 0.00 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | never | never | 35753 | 35753 | 0.00 |
| Portal as it is | transport priorities, 16 MiB | never | never | none | none | 0.00 |
| Portal as it is | room for everything | 649 | 1633 | 35374 | 35856 | 0.00 |
| Portal as it is | room, copies in the background | 403 | 5987 | 4182 | 6253 | 0.00 |
| QUIC's send window raised | nothing, 16 MiB | 2492 | never | 32375 | 34174 | 0.00 |
| QUIC's send window raised | `precede` today, 32 MiB | never | never | 35026 | 35516 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | never | never | 34723 | 34723 | 0.00 |
| QUIC's send window raised | transport priorities, 16 MiB | never | never | none | none | 0.00 |
| QUIC's send window raised | room for everything | 403 | 977 | 31945 | 34445 | 0.00 |
| QUIC's send window raised | room, copies in the background | 214 | 429 | 2214 | 2783 | 0.00 |

100 Mbit/s, 40 ms each way, 2% lost; by how many copies run

| | Way | `stop`, median ms | longest | picture, median ms | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | room for everything, 1 copy | 239 | 485 | 4200 | 5081 | 0.08 |
| Portal as it is | room for everything, 4 copies | 239 | 485 | 10331 | 11228 | 0.13 |
| Portal as it is | room, copies in the background, 1 copy | 239 | 402 | 2108 | 2895 | 0.01 |
| Portal as it is | room, copies in the background, 4 copies | 228 | 578 | 2000 | 2865 | 0.01 |
| QUIC's send window raised | room for everything, 1 copy | 239 | 459 | 4045 | 5580 | 0.09 |
| QUIC's send window raised | room for everything, 4 copies | 321 | 485 | 10143 | 12435 | 0.13 |
| QUIC's send window raised | room, copies in the background, 1 copy | 239 | 485 | 2132 | 3198 | 0.01 |
| QUIC's send window raised | room, copies in the background, 4 copies | 228 | 588 | 2127 | 3332 | 0.01 |
