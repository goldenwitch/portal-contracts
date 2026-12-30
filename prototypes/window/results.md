# What run.sh gave

20 Mbit/s, 20 ms each way; every copy is read

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 192 | 319 | 3959 | 1904 | 2615 | 6018 | 2.23 |
| Portal as it is | `precede` today, 32 MiB | 252 | 309 | 3094 | 2470 | 2955 | 7652 | 2.25 |
| Portal as it is | `precede` today, without the line for `look`, 32 MiB | 190 | 305 | 668 | 2469 | 3144 | 6769 | 2.25 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 194 | 303 | 635 | 2198 | 2760 | 11746 | 2.26 |
| Portal as it is | transport priorities, 16 MiB | 191 | 740 | 5559 | 1035 | 4055 | 9651 | 2.17 |
| Portal as it is | room for everything | 189 | 301 | never | 1763 | 2192 | 4443 | 2.22 |
| Portal as it is | room, copies in the background | 180 | 280 | 866 | 647 | 1620 | 7950 | 2.09 |
| QUIC's send window raised | nothing, 16 MiB | 177 | 280 | 1472 | 2557 | 3109 | 3977 | 2.27 |
| QUIC's send window raised | `precede` today, 32 MiB | 174 | 264 | 305 | 2458 | 2475 | 2486 | 2.25 |
| QUIC's send window raised | `precede` today, without the line for `look`, 32 MiB | 174 | 264 | 305 | 2458 | 2476 | 2476 | 2.25 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 174 | 264 | 304 | 2458 | 2476 | 2476 | 2.25 |
| QUIC's send window raised | transport priorities, 16 MiB | 188 | 527 | never | 786 | 1857 | 14240 | 2.05 |
| QUIC's send window raised | room for everything | 179 | 292 | 305 | 2458 | 2476 | 2485 | 2.26 |
| QUIC's send window raised | room, copies in the background | 164 | 244 | 284 | 259 | 278 | 371 | 1.14 |

20 Mbit/s, 20 ms each way; every copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 186 | 309 | 908 | 1861 | 2388 | 4142 | 2.22 |
| Portal as it is | `precede` today, 32 MiB | 192 | 308 | 2880 | 2468 | 2611 | 4495 | 2.25 |
| Portal as it is | `precede` today, without the line for `look`, 32 MiB | 178 | 231 | 2688 | 2469 | 2807 | 4863 | 2.25 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 190 | 301 | 505 | 2215 | 2375 | 3710 | 2.24 |
| Portal as it is | transport priorities, 16 MiB | 190 | 455 | never | 1007 | 3688 | 6639 | 2.14 |
| Portal as it is | room for everything | 185 | 297 | 1421 | 1772 | 2210 | 4642 | 2.21 |
| Portal as it is | room, copies in the background | 186 | 285 | 789 | 646 | 1251 | 2983 | 1.99 |
| QUIC's send window raised | nothing, 16 MiB | 185 | 292 | 400 | 2549 | 2832 | 3012 | 2.27 |
| QUIC's send window raised | `precede` today, 32 MiB | 194 | 302 | 371 | 2458 | 2476 | 2476 | 2.25 |
| QUIC's send window raised | `precede` today, without the line for `look`, 32 MiB | 175 | 286 | 305 | 2458 | 2476 | 2476 | 2.25 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 182 | 287 | 386 | 2458 | 2476 | 2486 | 2.25 |
| QUIC's send window raised | transport priorities, 16 MiB | 185 | 512 | 3548 | 746 | 1639 | 7064 | 2.01 |
| QUIC's send window raised | room for everything | 174 | 264 | 305 | 2458 | 2476 | 2600 | 2.26 |
| QUIC's send window raised | room, copies in the background | 164 | 244 | 284 | 259 | 278 | 371 | 1.14 |

20 Mbit/s, 20 ms each way; no copy is read

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | never | never | never | none | none | none | 0.00 |
| Portal as it is | `precede` today, 32 MiB | 146 | 186 | 251 | 178 | 178 | 245 | 0.00 |
| Portal as it is | `precede` today, without the line for `look`, 32 MiB | 151 | 187 | 251 | 178 | 178 | 245 | 0.00 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | never | never | never | none | none | none | 0.00 |
| Portal as it is | transport priorities, 16 MiB | never | never | never | none | none | none | 0.00 |
| Portal as it is | room for everything | 154 | 188 | 190 | 178 | 178 | 220 | 0.00 |
| Portal as it is | room, copies in the background | 150 | 187 | 190 | 178 | 178 | 245 | 0.00 |
| QUIC's send window raised | nothing, 16 MiB | never | never | never | none | none | none | 0.00 |
| QUIC's send window raised | `precede` today, 32 MiB | 149 | 186 | 191 | 178 | 178 | 220 | 0.00 |
| QUIC's send window raised | `precede` today, without the line for `look`, 32 MiB | 146 | 186 | 251 | 178 | 178 | 245 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 84 | 98 | never | 625 | 625 | 625 | 0.00 |
| QUIC's send window raised | transport priorities, 16 MiB | never | never | never | none | none | none | 0.00 |
| QUIC's send window raised | room for everything | 141 | 185 | 190 | 178 | 178 | 220 | 0.00 |
| QUIC's send window raised | room, copies in the background | 149 | 186 | 191 | 178 | 179 | 220 | 0.00 |

20 Mbit/s, 20 ms each way; no copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | never | never | never | none | none | none | 0.00 |
| Portal as it is | `precede` today, 32 MiB | 187 | never | never | 178 | 179 | 245 | 0.00 |
| Portal as it is | `precede` today, without the line for `look`, 32 MiB | 145 | 187 | 227 | 178 | 179 | 220 | 0.00 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | never | never | never | 202 | 625 | 625 | 0.00 |
| Portal as it is | transport priorities, 16 MiB | never | never | never | none | none | none | 0.00 |
| Portal as it is | room for everything | 143 | 185 | 192 | 178 | 179 | 239 | 0.00 |
| Portal as it is | room, copies in the background | 145 | 185 | 251 | 178 | 179 | 245 | 0.00 |
| QUIC's send window raised | nothing, 16 MiB | never | never | never | none | none | none | 0.00 |
| QUIC's send window raised | `precede` today, 32 MiB | 189 | never | never | 178 | 179 | 245 | 0.00 |
| QUIC's send window raised | `precede` today, without the line for `look`, 32 MiB | 140 | 183 | 191 | 178 | 179 | 222 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | never | never | never | 202 | 625 | 625 | 0.00 |
| QUIC's send window raised | transport priorities, 16 MiB | never | never | never | none | none | none | 0.00 |
| QUIC's send window raised | room for everything | 143 | 185 | 192 | 178 | 179 | 220 | 0.00 |
| QUIC's send window raised | room, copies in the background | 140 | 175 | 227 | 178 | 179 | 220 | 0.00 |

20 Mbit/s, 20 ms each way; by how many copies run

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | room for everything, 1 copy | 169 | 269 | 286 | 396 | 415 | 535 | 1.57 |
| Portal as it is | room for everything, 4 copies | 179 | 280 | 291 | 810 | 828 | 959 | 1.98 |
| Portal as it is | room, copies in the background, 1 copy | 168 | 269 | 284 | 259 | 278 | 371 | 1.14 |
| Portal as it is | room, copies in the background, 4 copies | 169 | 268 | 285 | 259 | 278 | 371 | 1.14 |
| QUIC's send window raised | room for everything, 1 copy | 165 | 261 | 286 | 396 | 415 | 535 | 1.57 |
| QUIC's send window raised | room for everything, 4 copies | 167 | 250 | 291 | 811 | 828 | 833 | 1.98 |
| QUIC's send window raised | room, copies in the background, 1 copy | 201 | 276 | 284 | 259 | 278 | 371 | 1.14 |
| QUIC's send window raised | room, copies in the background, 4 copies | 165 | 259 | 285 | 259 | 278 | 371 | 1.14 |

100 Mbit/s, 40 ms each way, 2% lost; every copy is read

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 839 | 1906 | never | 35543 | 39980 | 39980 | 0.15 |
| Portal as it is | `precede` today, 32 MiB | 813 | 1972 | 5350 | 33927 | 41133 | 41133 | 0.15 |
| Portal as it is | `precede` today, without the line for `look`, 32 MiB | 813 | 1972 | never | 35370 | 37577 | 37577 | 0.15 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 731 | 1796 | 8237 | 35022 | 37416 | 37416 | 0.15 |
| Portal as it is | transport priorities, 16 MiB | 826 | 2152 | never | 6038 | 8605 | 10598 | 0.10 |
| Portal as it is | room for everything | 731 | 1824 | never | 34939 | 37829 | 37829 | 0.15 |
| Portal as it is | room, copies in the background | 455 | 1438 | 7924 | 5576 | 8390 | 11692 | 0.09 |
| QUIC's send window raised | nothing, 16 MiB | 486 | 1409 | 2043 | 33524 | 36658 | 36658 | 0.15 |
| QUIC's send window raised | `precede` today, 32 MiB | 372 | 648 | 977 | 34616 | 36571 | 36571 | 0.14 |
| QUIC's send window raised | `precede` today, without the line for `look`, 32 MiB | 403 | 731 | 1141 | 35041 | 41894 | 41894 | 0.14 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 328 | 649 | 1551 | 35480 | 37383 | 37383 | 0.15 |
| QUIC's send window raised | transport priorities, 16 MiB | 1633 | 3217 | 4693 | 2897 | 4346 | 5218 | 0.04 |
| QUIC's send window raised | room for everything | 346 | 496 | 814 | 33634 | 36338 | 36338 | 0.15 |
| QUIC's send window raised | room, copies in the background | 239 | 332 | 429 | 2265 | 2841 | 3388 | 0.01 |

100 Mbit/s, 40 ms each way, 2% lost; every copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 758 | 1879 | 4366 | 35050 | 37218 | 37218 | 0.15 |
| Portal as it is | `precede` today, 32 MiB | 977 | 3838 | never | 35718 | 39796 | 39796 | 0.15 |
| Portal as it is | `precede` today, without the line for `look`, 32 MiB | 656 | 2398 | never | 35916 | 37552 | 37552 | 0.14 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 812 | 2290 | never | 32992 | 37074 | 37074 | 0.15 |
| Portal as it is | transport priorities, 16 MiB | 757 | 1862 | never | 6059 | 8774 | 10168 | 0.10 |
| Portal as it is | room for everything | 681 | 1627 | 2364 | 33953 | 37986 | 37986 | 0.15 |
| Portal as it is | room, copies in the background | 403 | 1167 | never | 5137 | 8469 | 9917 | 0.09 |
| QUIC's send window raised | nothing, 16 MiB | 541 | 1418 | 2125 | 35456 | 40936 | 40936 | 0.15 |
| QUIC's send window raised | `precede` today, 32 MiB | 485 | 1331 | 5826 | 35458 | 40888 | 40888 | 0.15 |
| QUIC's send window raised | `precede` today, without the line for `look`, 32 MiB | 403 | 681 | 882 | 35416 | 38746 | 38746 | 0.15 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 461 | 1469 | never | 35139 | 38308 | 38308 | 0.14 |
| QUIC's send window raised | transport priorities, 16 MiB | 1331 | 3185 | 5759 | 2870 | 4235 | 5167 | 0.04 |
| QUIC's send window raised | room for everything | 347 | 496 | 812 | 34598 | 36360 | 36360 | 0.15 |
| QUIC's send window raised | room, copies in the background | 239 | 332 | 443 | 2244 | 3061 | 3553 | 0.01 |

100 Mbit/s, 40 ms each way, 2% lost; no copy is read

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 1814 | never | never | 34500 | 38648 | 38648 | 0.00 |
| Portal as it is | `precede` today, 32 MiB | 373 | 649 | 1305 | 34819 | 39668 | 39668 | 0.00 |
| Portal as it is | `precede` today, without the line for `look`, 32 MiB | 402 | 676 | 1168 | 35158 | 37743 | 37743 | 0.00 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | 1084 | 2945 | never | 35751 | 39283 | 39283 | 0.00 |
| Portal as it is | transport priorities, 16 MiB | never | never | never | none | none | none | 0.00 |
| Portal as it is | room for everything | 486 | 1141 | 4611 | 34904 | 38615 | 38615 | 0.00 |
| Portal as it is | room, copies in the background | 432 | 971 | 5569 | 4536 | 6264 | 7398 | 0.00 |
| QUIC's send window raised | nothing, 16 MiB | 1551 | never | never | 35361 | 37973 | 37973 | 0.00 |
| QUIC's send window raised | `precede` today, 32 MiB | 403 | 676 | 1223 | 35049 | 40860 | 40860 | 0.00 |
| QUIC's send window raised | `precede` today, without the line for `look`, 32 MiB | 403 | 729 | 1059 | 35515 | 41142 | 41142 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 485 | 2099 | never | 35285 | 37615 | 37615 | 0.00 |
| QUIC's send window raised | transport priorities, 16 MiB | never | never | never | none | none | none | 0.00 |
| QUIC's send window raised | room for everything | 346 | 649 | 903 | 34822 | 40385 | 40385 | 0.00 |
| QUIC's send window raised | room, copies in the background | 239 | 346 | 484 | 2190 | 2989 | 3225 | 0.00 |

100 Mbit/s, 40 ms each way, 2% lost; no copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | nothing, 16 MiB | 2037 | never | never | 35308 | 37263 | 37263 | 0.00 |
| Portal as it is | `precede` today, 32 MiB | 403 | never | never | 34960 | 38084 | 38084 | 0.00 |
| Portal as it is | `precede` today, without the line for `look`, 32 MiB | 322 | 511 | 1141 | 35277 | 38008 | 38008 | 0.00 |
| Portal as it is | `precede`, smaller reserve, 16 MiB | never | never | never | 35558 | 39850 | 39850 | 0.00 |
| Portal as it is | transport priorities, 16 MiB | never | never | never | none | none | none | 0.00 |
| Portal as it is | room for everything | 486 | 977 | 1905 | 35734 | 37416 | 37416 | 0.00 |
| Portal as it is | room, copies in the background | 403 | 813 | 6990 | 4515 | 6260 | 6997 | 0.00 |
| QUIC's send window raised | nothing, 16 MiB | 1803 | never | never | 34829 | 38608 | 38608 | 0.00 |
| QUIC's send window raised | `precede` today, 32 MiB | 485 | never | never | 34944 | 40051 | 40051 | 0.00 |
| QUIC's send window raised | `precede` today, without the line for `look`, 32 MiB | 402 | 710 | 977 | 35636 | 40154 | 40154 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, 16 MiB | 6440 | never | never | 35855 | 37346 | 37346 | 0.00 |
| QUIC's send window raised | transport priorities, 16 MiB | never | never | never | none | none | none | 0.00 |
| QUIC's send window raised | room for everything | 403 | 649 | 977 | 35558 | 39138 | 39138 | 0.00 |
| QUIC's send window raised | room, copies in the background | 239 | 402 | 511 | 2164 | 2952 | 3321 | 0.00 |

100 Mbit/s, 40 ms each way, 2% lost; by how many copies run

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | room for everything, 1 copy | 239 | 333 | 522 | 4322 | 5173 | 6150 | 0.08 |
| Portal as it is | room for everything, 4 copies | 246 | 403 | 567 | 10553 | 11845 | 12218 | 0.12 |
| Portal as it is | room, copies in the background, 1 copy | 239 | 358 | 674 | 2322 | 3045 | 3417 | 0.01 |
| Portal as it is | room, copies in the background, 4 copies | 239 | 338 | 780 | 2378 | 3045 | 3470 | 0.01 |
| QUIC's send window raised | room for everything, 1 copy | 239 | 332 | 511 | 4297 | 5375 | 5755 | 0.08 |
| QUIC's send window raised | room for everything, 4 copies | 241 | 414 | 593 | 10910 | 11768 | 12435 | 0.12 |
| QUIC's send window raised | room, copies in the background, 1 copy | 239 | 321 | 462 | 2226 | 3013 | 3225 | 0.01 |
| QUIC's send window raised | room, copies in the background, 4 copies | 239 | 332 | 512 | 2314 | 2952 | 3133 | 0.01 |

# With `repaired-precede.patch`

20 Mbit/s, 20 ms each way; every copy is read

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 206 | 302 | 4081 | 2306 | 2381 | 5278 | 2.24 |
| QUIC's send window raised | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 174 | 264 | 305 | 2458 | 2476 | 2480 | 2.25 |

20 Mbit/s, 20 ms each way; every copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 202 | 304 | 2374 | 2305 | 2379 | 6202 | 2.24 |
| QUIC's send window raised | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 186 | 297 | 305 | 2458 | 2476 | 2476 | 2.25 |

20 Mbit/s, 20 ms each way; no copy is read

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 91 | 91 | 91 | 262 | 262 | 262 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 91 | 91 | 91 | 262 | 262 | 262 | 0.00 |

20 Mbit/s, 20 ms each way; no copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 91 | 91 | 91 | 262 | 262 | 262 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 91 | 91 | 91 | 262 | 262 | 262 | 0.00 |

100 Mbit/s, 40 ms each way, 2% lost; every copy is read

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 758 | 1795 | 2973 | 35615 | 39156 | 39156 | 0.14 |
| QUIC's send window raised | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 403 | 649 | 977 | 36104 | 37061 | 37061 | 0.14 |

100 Mbit/s, 40 ms each way, 2% lost; every copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 650 | 1551 | 5157 | 36034 | 36681 | 36681 | 0.15 |
| QUIC's send window raised | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 403 | 730 | 839 | 34493 | 36250 | 36250 | 0.15 |

100 Mbit/s, 40 ms each way, 2% lost; no copy is read

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 403 | 895 | 1950 | 35503 | 37535 | 37535 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 397 | 731 | 1059 | 35064 | 40759 | 40759 | 0.00 |

100 Mbit/s, 40 ms each way, 2% lost; no copy is read, and a `look` opens before each `stop`

| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Portal as it is | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 485 | 988 | 1879 | 35729 | 37729 | 37729 | 0.00 |
| QUIC's send window raised | `precede`, smaller reserve, three repairs, pictures ranked, 16 MiB | 379 | 649 | 977 | 35004 | 37353 | 37353 | 0.00 |
