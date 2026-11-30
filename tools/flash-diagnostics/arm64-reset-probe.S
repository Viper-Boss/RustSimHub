// SPDX-License-Identifier: AGPL-3.0-only
// ARM64 Linux Image header followed by a RAM-only PSCI reset probe.
.section .text
.global _start
_start:
    b start
    nop
    .quad 0x80000
    .quad 0x1000
    .quad 0xa
    .quad 0
    .quad 0
    .quad 0
    .long 0x644d5241
    .long 0
start:
    mrs x4, cntfrq_el0
    mov x5, #HOLD_SECONDS
    mul x4, x4, x5
    isb
    mrs x5, cntpct_el0
again:
    isb
    mrs x6, cntpct_el0
    sub x6, x6, x5
    cmp x6, x4
    b.lo again
    movz x0, #9
    movk x0, #0x8400, lsl #16
    mov x1, xzr
    mov x2, xzr
    mov x3, xzr
    dsb sy
    smc #0
idle:
    wfe
    b idle
