//! The PowerPC instructions of the console's main processor (PowerPC Architecture Book I to III, and the Vector/SIMD
//! Multimedia Extension with the Cell's unaligned loads and stores).

/// One instruction word. The field names are the manuals'.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Insn(pub u32);

macro_rules! fields {
    ($($(#[$m:meta])* $name:ident: $first:literal..=$last:literal;)*) => {
        $($(#[$m])* #[inline] pub fn $name(self) -> usize {
            ((self.0 >> (31 - $last)) & ((1 << ($last - $first + 1)) - 1)) as usize
        })*
    };
}

impl Insn {
    fields! {
        primary: 0..=5;
        rd: 6..=10;
        ra: 11..=15;
        rb: 16..=20;
        rc: 21..=25;
        /// `rlw*`: first bit of the mask.
        mb: 21..=25;
        /// `rlw*`: last bit of the mask.
        me: 26..=30;
        /// Shift amount of the 32-bit rotates, and `NB` of the string moves.
        sh: 16..=20;
        crfd: 6..=8;
        crfs: 11..=13;
        /// The mask of `mtcrf`.
        crm: 12..=19;
        /// The mask of `mtfsf`.
        fm: 7..=14;
    }
    /// The record bit: set CR0 (or CR1) from the result.
    pub fn rcbit(self) -> bool {
        self.0 & 1 != 0
    }
    /// The link bit of a branch.
    pub fn lk(self) -> bool {
        self.0 & 1 != 0
    }
    pub fn aa(self) -> bool {
        self.0 & 2 != 0
    }
    /// The overflow-enable bit.
    pub fn oe(self) -> bool {
        self.0 & 0x400 != 0
    }
    /// 64-bit (`L`) form of a comparison.
    pub fn l(self) -> bool {
        self.0 & 0x0020_0000 != 0
    }
    pub fn simm(self) -> i64 {
        i64::from(self.0 as u16 as i16)
    }
    pub fn uimm(self) -> u64 {
        u64::from(self.0 as u16)
    }
    /// The displacement of the 64-bit loads and stores.
    pub fn ds(self) -> i64 {
        i64::from((self.0 & 0xFFFC) as u16 as i16)
    }
    /// Shift amount of the 64-bit rotates.
    pub fn sh64(self) -> u32 {
        (self.0 >> 11 & 31) | (self.0 & 2) << 4
    }
    /// Mask bound of the 64-bit rotates.
    pub fn mb64(self) -> u32 {
        (self.0 >> 6 & 31) | (self.0 & 0x20)
    }
    /// Special register number.
    pub fn spr(self) -> u32 {
        (self.0 >> 16 & 31) | (self.0 >> 6 & 0x3E0)
    }
    /// Where a direct branch at `at` goes.
    pub fn target(self, at: u32) -> u32 {
        let off = if self.primary() == 18 {
            ((self.0 & 0x03FF_FFFC) << 6) as i32 >> 6
        } else {
            i32::from((self.0 & 0xFFFC) as u16 as i16)
        };
        if self.aa() { off as u32 } else { at.wrapping_add(off as u32) }
    }
    /// A conditional branch that is always taken.
    pub fn always(self) -> bool {
        self.rd() & 0b10100 == 0b10100
    }
    /// The vector shift amount of `vsldoi`.
    pub fn vsh(self) -> usize {
        self.rc() & 15
    }
}

macro_rules! ops {
    ($($name:ident)*) => {
        /// What an instruction does; `b_` and `std_` are `b` and `std`, which mean something else in Rust. Forms that differ in a flag (`.`, `o`, `l`, `a`) are one entry.
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Op { $($name),* }
        impl Op {
            pub const ALL: &[Op] = &[$(Op::$name),*];
            pub fn name(self) -> &'static str {
                match self { $(Op::$name => stringify!($name).trim_end_matches('_')),* }
            }
        }
    };
}

ops! {
    tdi twi mulli subfic cmpli cmpi addic addic_rc addi addis bc sc b_ mcrf bclr crnor crandc isync crxor crnand crand
    creqv crorc cror bcctr rlwimi rlwinm rlwnm ori oris xori xoris andi_rc andis_rc rldicl rldicr rldic rldimi rldcl
    rldcr cmp tw lvsl lvebx subfc mulhdu addc mulhwu mfcr lwarx ldx lwzx slw cntlzw sld and cmpl lvsr lvehx subf ldux
    dcbst lwzux cntlzd andc td lvewx mulhd mulhw ldarx dcbf lbzx lvx neg lbzux nor stvebx subfe adde mtcrf stdx stwcx
    stwx stvehx stdux stwux stvewx subfze addze stdcx stbx stvx subfme mulld addme mullw dcbtst stbux add dcbt lhzx eqv
    lhzux xor mfspr lwax lhax mftb lwaux lhaux sthx orc sthux or divdu divwu mtspr nand divd divw lvlx ldbrx lswx lwbrx
    lfsx srw srd lvrx lfsux lswi sync lfdx lfdux stvlx stdbrx stswx stwbrx stfsx stvrx stfsux stswi stfdx stfdux lhbrx
    sraw srad dss srawi sradi eieio sthbrx extsh extsb icbi stfiwx extsw dcbz lwz lwzu lbz lbzu stw stwu stb stbu lhz
    lhzu lha lhau sth sthu lmw stmw lfs lfsu lfd lfdu stfs stfsu stfd stfdu ld ldu lwa std_ stdu fdivs fsubs fadds
    fsqrts fres fmuls fmsubs fmadds fnmsubs fnmadds fcmpu frsp fctiw fctiwz fdiv fsub fadd fsqrt fsel fmul frsqrte
    fmsub fmadd fnmsub fnmadd fcmpo mtfsb1 fneg mcrfs mtfsb0 fmr mtfsfi fnabs fabs mffs mtfsf fctid fctidz fcfid
    vmaddfp vnmsubfp vsel vperm vsldoi vmhaddshs vmhraddshs vmladduhm vmsumubm vmsummbm vmsumuhm vmsumuhs vmsumshm
    vmsumshs vaddubm vadduhm vadduwm vaddcuw vaddubs vadduhs vadduws vaddsbs vaddshs vaddsws vsububm vsubuhm vsubuwm
    vsubcuw vsububs vsubuhs vsubuws vsubsbs vsubshs vsubsws vmaxub vmaxuh vmaxuw vmaxsb vmaxsh vmaxsw vminub vminuh
    vminuw vminsb vminsh vminsw vavgub vavguh vavguw vavgsb vavgsh vavgsw vrlb vrlh vrlw vslb vslh vslw vsl vsrb vsrh
    vsrw vsr vsrab vsrah vsraw vand vandc vor vxor vnor mfvscr mtvscr vslo vsro vmuloub vmulouh vmulosb vmulosh
    vmuleub vmuleuh vmulesb vmulesh vsum4ubs vsum4sbs vsum4shs vsum2sws vsumsws vaddfp vsubfp vrefp vrsqrtefp vexptefp
    vlogefp vrfin vrfiz vrfip vrfim vcfux vcfsx vctuxs vctsxs vmaxfp vminfp vmrghb vmrghh vmrghw vmrglb vmrglh vmrglw
    vspltb vsplth vspltw vspltisb vspltish vspltisw vpkuhum vpkuwum vpkuhus vpkuwus vpkshus vpkswus vpkshss vpkswss
    vpkpx vupkhsb vupkhsh vupkhpx vupklsb vupklsh vupklpx vcmpequb vcmpequh vcmpequw vcmpeqfp vcmpgefp vcmpgtub
    vcmpgtuh vcmpgtuw vcmpgtfp vcmpgtsb vcmpgtsh vcmpgtsw vcmpbfp
}

/// What `raw` is, or `None` when it is no instruction this processor has.
pub fn decode(raw: u32) -> Option<Op> {
    use Op::*;
    let xo10 = raw >> 1 & 0x3FF;
    Some(match raw >> 26 {
        2 => tdi,
        3 => twi,
        4 => return decode_vector(raw),
        7 => mulli,
        8 => subfic,
        10 => cmpli,
        11 => cmpi,
        12 => addic,
        13 => addic_rc,
        14 => addi,
        15 => addis,
        16 => bc,
        17 if raw & 2 != 0 => sc,
        18 => b_,
        19 => match xo10 {
            0 => mcrf,
            16 => bclr,
            33 => crnor,
            129 => crandc,
            150 => isync,
            193 => crxor,
            225 => crnand,
            257 => crand,
            289 => creqv,
            417 => crorc,
            449 => cror,
            528 => bcctr,
            _ => return None,
        },
        20 => rlwimi,
        21 => rlwinm,
        23 => rlwnm,
        24 => ori,
        25 => oris,
        26 => xori,
        27 => xoris,
        28 => andi_rc,
        29 => andis_rc,
        30 => match raw >> 1 & 0xF {
            0 | 1 => rldicl,
            2 | 3 => rldicr,
            4 | 5 => rldic,
            6 | 7 => rldimi,
            8 => rldcl,
            9 => rldcr,
            _ => return None,
        },
        31 => return decode_31(xo10),
        32 => lwz,
        33 => lwzu,
        34 => lbz,
        35 => lbzu,
        36 => stw,
        37 => stwu,
        38 => stb,
        39 => stbu,
        40 => lhz,
        41 => lhzu,
        42 => lha,
        43 => lhau,
        44 => sth,
        45 => sthu,
        46 => lmw,
        47 => stmw,
        48 => lfs,
        49 => lfsu,
        50 => lfd,
        51 => lfdu,
        52 => stfs,
        53 => stfsu,
        54 => stfd,
        55 => stfdu,
        58 => match raw & 3 {
            0 => ld,
            1 => ldu,
            2 => lwa,
            _ => return None,
        },
        59 => match raw >> 1 & 0x1F {
            18 => fdivs,
            20 => fsubs,
            21 => fadds,
            22 => fsqrts,
            24 => fres,
            25 => fmuls,
            28 => fmsubs,
            29 => fmadds,
            30 => fnmsubs,
            31 => fnmadds,
            _ => return None,
        },
        62 => match raw & 3 {
            0 => std_,
            1 => stdu,
            _ => return None,
        },
        63 => match raw >> 1 & 0x1F {
            18 => fdiv,
            20 => fsub,
            21 => fadd,
            22 => fsqrt,
            23 => fsel,
            25 => fmul,
            26 => frsqrte,
            28 => fmsub,
            29 => fmadd,
            30 => fnmsub,
            31 => fnmadd,
            _ => match xo10 {
                0 => fcmpu,
                12 => frsp,
                14 => fctiw,
                15 => fctiwz,
                32 => fcmpo,
                38 => mtfsb1,
                40 => fneg,
                64 => mcrfs,
                70 => mtfsb0,
                72 => fmr,
                134 => mtfsfi,
                136 => fnabs,
                264 => fabs,
                583 => mffs,
                711 => mtfsf,
                814 => fctid,
                815 => fctidz,
                846 => fcfid,
                _ => return None,
            },
        },
        _ => return None,
    })
}

fn decode_31(xo: u32) -> Option<Op> {
    use Op::*;
    // The arithmetic with an overflow bit: that bit is the top one of the field.
    match xo & 0x1FF {
        8 => return Some(subfc),
        10 => return Some(addc),
        40 => return Some(subf),
        104 => return Some(neg),
        136 => return Some(subfe),
        138 => return Some(adde),
        200 => return Some(subfze),
        202 => return Some(addze),
        232 => return Some(subfme),
        233 => return Some(mulld),
        234 => return Some(addme),
        235 => return Some(mullw),
        266 => return Some(add),
        457 => return Some(divdu),
        459 => return Some(divwu),
        489 => return Some(divd),
        491 => return Some(divw),
        _ => {}
    }
    Some(match xo {
        0 => cmp,
        4 => tw,
        6 => lvsl,
        7 => lvebx,
        9 => mulhdu,
        11 => mulhwu,
        19 => mfcr,
        20 => lwarx,
        21 => ldx,
        23 => lwzx,
        24 => slw,
        26 => cntlzw,
        27 => sld,
        28 => and,
        32 => cmpl,
        38 => lvsr,
        39 => lvehx,
        53 => ldux,
        54 => dcbst,
        55 => lwzux,
        58 => cntlzd,
        60 => andc,
        68 => td,
        71 => lvewx,
        73 => mulhd,
        75 => mulhw,
        84 => ldarx,
        86 => dcbf,
        87 => lbzx,
        103 | 359 => lvx,
        119 => lbzux,
        124 => nor,
        135 => stvebx,
        144 => mtcrf,
        149 => stdx,
        150 => stwcx,
        151 => stwx,
        167 => stvehx,
        181 => stdux,
        183 => stwux,
        199 => stvewx,
        214 => stdcx,
        215 => stbx,
        231 | 487 => stvx,
        246 => dcbtst,
        247 => stbux,
        278 => dcbt,
        279 => lhzx,
        284 => eqv,
        311 => lhzux,
        316 => xor,
        339 => mfspr,
        341 => lwax,
        343 => lhax,
        371 => mftb,
        373 => lwaux,
        375 => lhaux,
        407 => sthx,
        412 => orc,
        439 => sthux,
        444 => or,
        467 => mtspr,
        476 => nand,
        519 | 775 => lvlx,
        532 => ldbrx,
        533 => lswx,
        534 => lwbrx,
        535 => lfsx,
        536 => srw,
        539 => srd,
        551 | 807 => lvrx,
        567 => lfsux,
        597 => lswi,
        598 => sync,
        599 => lfdx,
        631 => lfdux,
        647 | 903 => stvlx,
        660 => stdbrx,
        661 => stswx,
        662 => stwbrx,
        663 => stfsx,
        679 | 935 => stvrx,
        695 => stfsux,
        725 => stswi,
        727 => stfdx,
        759 => stfdux,
        790 => lhbrx,
        792 => sraw,
        794 => srad,
        342 | 374 | 822 => dss,
        824 => srawi,
        826 | 827 => sradi,
        854 => eieio,
        918 => sthbrx,
        922 => extsh,
        954 => extsb,
        982 => icbi,
        983 => stfiwx,
        986 => extsw,
        1014 => dcbz,
        _ => return None,
    })
}

fn decode_vector(raw: u32) -> Option<Op> {
    use Op::*;
    Some(match raw & 0x3F {
        32 => vmhaddshs,
        33 => vmhraddshs,
        34 => vmladduhm,
        36 => vmsumubm,
        37 => vmsummbm,
        38 => vmsumuhm,
        39 => vmsumuhs,
        40 => vmsumshm,
        41 => vmsumshs,
        42 => vsel,
        43 => vperm,
        44 => vsldoi,
        46 => vmaddfp,
        47 => vnmsubfp,
        // The comparisons have a record bit at the top of the field.
        6 | 7 => match raw & 0x3FF {
            6 => vcmpequb,
            70 => vcmpequh,
            134 => vcmpequw,
            198 => vcmpeqfp,
            454 => vcmpgefp,
            518 => vcmpgtub,
            582 => vcmpgtuh,
            646 => vcmpgtuw,
            710 => vcmpgtfp,
            774 => vcmpgtsb,
            838 => vcmpgtsh,
            902 => vcmpgtsw,
            966 => vcmpbfp,
            _ => return None,
        },
        _ => match raw & 0x7FF {
            0 => vaddubm,
            64 => vadduhm,
            128 => vadduwm,
            384 => vaddcuw,
            512 => vaddubs,
            576 => vadduhs,
            640 => vadduws,
            768 => vaddsbs,
            832 => vaddshs,
            896 => vaddsws,
            1024 => vsububm,
            1088 => vsubuhm,
            1152 => vsubuwm,
            1408 => vsubcuw,
            1536 => vsububs,
            1600 => vsubuhs,
            1664 => vsubuws,
            1792 => vsubsbs,
            1856 => vsubshs,
            1920 => vsubsws,
            2 => vmaxub,
            66 => vmaxuh,
            130 => vmaxuw,
            258 => vmaxsb,
            322 => vmaxsh,
            386 => vmaxsw,
            514 => vminub,
            578 => vminuh,
            642 => vminuw,
            770 => vminsb,
            834 => vminsh,
            898 => vminsw,
            1026 => vavgub,
            1090 => vavguh,
            1154 => vavguw,
            1282 => vavgsb,
            1346 => vavgsh,
            1410 => vavgsw,
            4 => vrlb,
            68 => vrlh,
            132 => vrlw,
            260 => vslb,
            324 => vslh,
            388 => vslw,
            452 => vsl,
            516 => vsrb,
            580 => vsrh,
            644 => vsrw,
            708 => vsr,
            772 => vsrab,
            836 => vsrah,
            900 => vsraw,
            1028 => vand,
            1092 => vandc,
            1156 => vor,
            1220 => vxor,
            1284 => vnor,
            1540 => mfvscr,
            1604 => mtvscr,
            1036 => vslo,
            1100 => vsro,
            8 => vmuloub,
            72 => vmulouh,
            264 => vmulosb,
            328 => vmulosh,
            520 => vmuleub,
            584 => vmuleuh,
            776 => vmulesb,
            840 => vmulesh,
            1544 => vsum4ubs,
            1800 => vsum4sbs,
            1608 => vsum4shs,
            1672 => vsum2sws,
            1928 => vsumsws,
            10 => vaddfp,
            74 => vsubfp,
            266 => vrefp,
            330 => vrsqrtefp,
            394 => vexptefp,
            458 => vlogefp,
            522 => vrfin,
            586 => vrfiz,
            650 => vrfip,
            714 => vrfim,
            778 => vcfux,
            842 => vcfsx,
            906 => vctuxs,
            970 => vctsxs,
            1034 => vmaxfp,
            1098 => vminfp,
            12 => vmrghb,
            76 => vmrghh,
            140 => vmrghw,
            268 => vmrglb,
            332 => vmrglh,
            396 => vmrglw,
            524 => vspltb,
            588 => vsplth,
            652 => vspltw,
            780 => vspltisb,
            844 => vspltish,
            908 => vspltisw,
            14 => vpkuhum,
            78 => vpkuwum,
            142 => vpkuhus,
            206 => vpkuwus,
            270 => vpkshus,
            334 => vpkswus,
            398 => vpkshss,
            462 => vpkswss,
            782 => vpkpx,
            526 => vupkhsb,
            590 => vupkhsh,
            846 => vupkhpx,
            654 => vupklsb,
            718 => vupklsh,
            974 => vupklpx,
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_from_the_manuals() {
        for (raw, op) in [
            (0x4E80_0020, Op::bclr),
            (0x4E80_0420, Op::bcctr),
            (0x6000_0000, Op::ori),
            (0x7C08_02A6, Op::mfspr),
            (0xF821_FF91, Op::stdu),
            (0xE842_0004u32 & !3, Op::ld),
            (0x7C63_1A14, Op::add),
            (0x7C63_1E14, Op::add), // addo
            (0x4400_0002, Op::sc),
            (0x1000_04C4, Op::vxor),
            (0x7C00_04AC, Op::sync),
        ] {
            assert_eq!(decode(raw), Some(op), "{raw:08x}");
        }
        assert_eq!(decode(0), None);
        assert_eq!(decode(0xFFFF_FFFF), Some(Op::fnmadd));
    }

    #[test]
    fn fields() {
        let i = Insn(0xF821_FF91); // stdu r1,-0x70(r1)
        assert_eq!((i.rd(), i.ra(), i.ds()), (1, 1, -0x70));
        assert_eq!(Insn(0x7C08_02A6).spr(), 8); // mflr r0
        assert_eq!(Insn(0x4BFF_FFFC).target(0x1000), 0xFFC);
        assert_eq!(Insn(0x4182_0008).target(0x1000), 0x1008);
        assert!(Insn(0x4E80_0020).always() && !Insn(0x4182_0008).always());
        let i = Insn(0x7863_0020); // clrldi r3,r3,32 = rldicl r3,r3,0,32
        assert_eq!((decode(i.0), i.sh64(), i.mb64()), (Some(Op::rldicl), 0, 32));
    }

    #[test]
    fn every_name_is_reached() {
        let mut seen: std::collections::HashSet<Op> = std::collections::HashSet::new();
        for primary in 0..64u32 {
            for low in 0..0x800u32 {
                seen.extend(decode(primary << 26 | low));
            }
        }
        let never: Vec<_> = Op::ALL.iter().filter(|o| !seen.contains(o)).collect();
        assert!(never.is_empty(), "{never:?}");
    }
}
