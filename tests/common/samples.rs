pub const CROWN: &[&str] = &[
    "ISA*00*          *00*          *ZZ*EXDENTALPLAN   *ZZ*MAPLEDENTAL    *261120*0915*^*00501*000000101*0*P*:",
    "GS*HP*EXDENTALPLAN*MAPLEDENTAL*20261120*0915*101*X*005010X221A1",
    "ST*835*0001",
    "BPR*I*732.5*C*CHK************20261120",
    "TRN*1*0004512788*1941234567",
    "REF*EV*MAPLEDENTAL",
    "DTM*405*20261120",
    "N1*PR*EXAMPLE DENTAL PLAN*XV*99999",
    "N3*PO BOX 1000",
    "N4*SACRAMENTO*CA*95814",
    "N1*PE*MAPLE STREET DENTAL*XX*1234567893",
    "REF*TJ*123456789",
    "LX*1",
    "CLP*01JD3K7Q2M8X5V9R4T6W1Y0ZAB*1*1800*732.5*732.5*12*EDP2026324000017*11*1",
    "NM1*QC*1*RIVERA*ELENA****MI*XJ4400217",
    "NM1*82*1*OKAFOR*DANIEL****XX*1098765432",
    "DTM*050*20261105",
    "AMT*AU*1465",
    "SVC*AD:D2740*1450*590**1",
    "DTM*472*20261028",
    "CAS*CO*45*270",
    "CAS*PR*2*590",
    "REF*6R*1",
    "AMT*B6*1180",
    "SVC*AD:D2950*350*142.5**1",
    "DTM*472*20261028",
    "CAS*CO*45*65",
    "CAS*PR*2*142.5",
    "REF*6R*2",
    "AMT*B6*285",
    "SE*29*0001",
    "GE*1*101",
    "IEA*1*000000101",
];

pub const PREDETERMINATION: &[&str] = &[
    "ISA*00*          *00*          *ZZ*EXDENTALPLAN   *ZZ*MAPLEDENTAL    *261118*0915*^*00501*000000102*0*P*>",
    "GS*HP*EXDENTALPLAN*MAPLEDENTAL*20261118*0915*102*X*005010X221A1",
    "ST*835*0001",
    "BPR*H*0*C*NON************20261118",
    "TRN*1*PTE20261118000042*1941234567",
    "DTM*405*20261118",
    "N1*PR*EXAMPLE DENTAL PLAN*XV*99999",
    "N1*PE*MAPLE STREET DENTAL*XX*1234567893",
    "LX*1",
    "CLP*01JD4A9C3E7G5H2K8M6N0P1QRS*25*1800*0*732.5*12*PTE2026322000042",
    "NM1*QC*1*RIVERA*ELENA****MI*XJ4400217",
    "SVC*AD>D2740*1450*0**1",
    "DTM*472*19000101",
    "CAS*CO*45*270",
    "CAS*PR*2*590",
    "CAS*OA*101*590",
    "AMT*B6*1180",
    "SVC*AD>D2950*350*0**1",
    "DTM*472*19000101",
    "CAS*CO*45*65",
    "CAS*PR*2*142.5",
    "CAS*OA*101*142.5",
    "AMT*B6*285",
    "SE*22*0001",
    "GE*1*102",
    "IEA*1*000000102",
];

pub const MIXED: &[&str] = &[
    "ISA*00*          *00*          *ZZ*EXDENTALPLAN   *ZZ*MAPLEDENTAL    *261121*0915*^*00501*000000103*0*P*:",
    "GS*HP*EXDENTALPLAN*MAPLEDENTAL*20261121*0915*103*X*005010X221A1",
    "ST*835*0001",
    "BPR*I*0*C*NON************20261121",
    "TRN*1*RA20261121000311*1941234567",
    "REF*EV*MAPLEDENTAL",
    "DTM*405*20261121",
    "N1*PR*EXAMPLE DENTAL PLAN*XV*99999",
    "N3*PO BOX 1000",
    "N4*SACRAMENTO*CA*95814",
    "N1*PE*MAPLE STREET DENTAL*XX*1234567893",
    "REF*TJ*123456789",
    "LX*1",
    "CLP*01JD5B2D4F6H8K0M3P5R7T9VWX*4*285*0**12*EDP2026325000101*11*1",
    "NM1*QC*1*NAKAMURA*JOEL****MI*KT2200981",
    "SVC*AD:D4341*285*0**1",
    "DTM*472*20261030",
    "CAS*CO*16*200**96*85",
    "LQ*HE*N26",
    "CLP*01JD3K7Q2M8X5V9R4T6W1Y0ZAB*22*-1800*-732.5*-732.5*12*EDP2026324000017*11*1",
    "NM1*QC*1*RIVERA*ELENA****MI*XJ4400217",
    "SVC*AD:D2740*-1450*-590",
    "DTM*472*20261028",
    "CAS*CO*45*-270",
    "CAS*PR*2*-590",
    "SVC*AD:D2950*-350*-142.5",
    "DTM*472*20261028",
    "CAS*CO*45*-65",
    "CAS*PR*2*-142.5",
    "CLP*01JD6C1E3G5J7M9P2R4T6V8XYZ*1*120*96**12*EDP2026325000102*11*1",
    "NM1*QC*1*ABARA*CHIDI****MI*MM7781002",
    "SVC*AD:D1110*120*96**1",
    "DTM*472*20261103",
    "CAS*CO*45*24",
    "AMT*B6*96",
    "PLB*1234567893*20261231*L6*-1.25*FB:RA20261121000311*-635.25",
    "SE*35*0001",
    "GE*1*103",
    "IEA*1*000000103",
];

pub fn text(lines: &[&str], eol: &str) -> String {
    lines.iter().map(|line| format!("{line}~{eol}")).collect()
}

pub fn body(sample: &[&str]) -> Vec<String> {
    sample[3..sample.len() - 3]
        .iter()
        .map(|line| line.replace('>', ":"))
        .collect()
}

pub fn x12(bodies: &[Vec<String>]) -> String {
    let mut lines = vec![CROWN[0].to_string(), CROWN[1].to_string()];
    for (index, set) in bodies.iter().enumerate() {
        let control = format!("{:04}", index + 1);
        lines.push(format!("ST*835*{control}"));
        lines.extend(set.iter().cloned());
        lines.push(format!("SE*{}*{control}", set.len() + 2));
    }
    lines.push(format!("GE*{}*101", bodies.len()));
    lines.push("IEA*1*000000101".to_string());
    lines.iter().map(|line| format!("{line}~\n")).collect()
}
