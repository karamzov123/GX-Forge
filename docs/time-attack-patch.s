# gx-forge: start a race on STAGE with MACHINE as the game boots (its logos scene).
# Called once per frame from a hook at VIWaitForRetrace. MODE 2 = Time Attack,
# 3 = practice (RACERS machines, CLASS).
.set MODE, 2
.set CLASS, 3
.set RACERS, 1
# State word: 0.. frames counted at the title, -2 race requested, -1 done.
.set STAGE, 9
.set MACHINE, 6
.set WAIT, 5
start:
    stwu 1,-0x60(1)
    mflr 0
    stw 0,0x64(1)
    stw 31,0x5C(1)
    stw 30,0x58(1)
    stw 29,0x54(1)
    stw 28,0x50(1)
    lis 31,0x8000
    ori 31,31,0x20F0
    lwz 0,0(31)
    cmpwi 0,-1
    beq done
    lis 12,0x8000
    lwz 12,0x30C8(12)            # first loaded module
    cmpwi 12,0
    beq done
    lwz 0,0(12)
    cmpwi 0,1                    # main.rel
    bne done
    lwz 11,0x10(12)              # its section table
    lwz 30,0x8(11)
    rlwinm 30,30,0,0,30          # .text
    lwz 28,0x28(11)              # .data
    lwz 29,0x30(11)              # .bss
    lwz 0,0(31)
    cmpwi 0,-2
    beq requested
    lha 0,0x960(29)              # the title's mode,
    cmpwi 0,0xA
    bne reset
    lha 0,0x962(29)              # its first scene (the logos)
    cmpwi 0,0x9E
    bne reset
    lwz 0,0x968(29)              # nothing requested
    cmpwi 0,-1
    bne reset
    lwz 4,0(31)
    addi 4,4,1
    stw 4,0(31)
    cmpwi 4,WAIT
    blt done
    lis 0,2                      # request the race mode
    ori 0,0,0xFFFF
    stw 0,0x968(29)
    li 0,-2
    stw 0,0(31)
    b done
requested:
    lha 0,0x960(29)              # the race mode has begun: say what to race
    cmpwi 0,2
    bne done
    li 0,MODE                    # the mode a race starts in
    stb 0,0x5B7C(28)
    li 3,0
    li 4,CLASS
    li 5,1
    li 6,STAGE
    li 7,1
    li 8,RACERS
    li 9,0
    addis 12,30,0x3ED8C@ha
    addi 12,12,0x3ED8C@l
    mtctr 12
    bctrl
    lis 0,MACHINE                # player record: 00 machine 01 00 | 00 00 'A' 'V' | 20 20 20 32
    ori 0,0,0x0100
    stw 0,0x8(1)
    li 0,0x4156
    stw 0,0xC(1)
    lis 0,0x2020
    ori 0,0,0x2032
    stw 0,0x10(1)
    li 3,1
    addi 4,1,0x8
    addis 12,30,0x3EC88@ha
    addi 12,12,0x3EC88@l
    mtctr 12
    bctrl
    li 3,1
    addis 12,30,0x3EF08@ha
    addi 12,12,0x3EF08@l
    mtctr 12
    bctrl
    li 0,-1
    stw 0,0(31)
    b done
reset:
    li 0,0
    stw 0,0(31)
done:
    lwz 28,0x50(1)
    lwz 29,0x54(1)
    lwz 30,0x58(1)
    lwz 31,0x5C(1)
    lwz 0,0x64(1)
    mtlr 0
    addi 1,1,0x60
    mflr 0                       # the instruction the hook replaced
    b start + (0x8001AF68 - 0x80002100)
