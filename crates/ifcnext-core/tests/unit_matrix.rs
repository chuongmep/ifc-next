//! Values with a unit of their own, for each kind of unit and with and without a
//! unit of that kind in the project: what queries show, filter and add up, the
//! unit they name and what rules see must be the same thing.

use ifcnext_core::meta::field_units;
use ifcnext_core::query::{group, Filter, Query};
use ifcnext_core::units::Units;
use ifcnext_core::Model;

const UNITS: &str = "\
#10=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#12=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(0.3048),#11);
#13=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,'FOOT',#12);
#14=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);
#15=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);
#16=IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.);
#17=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);
#18=IFCSIUNIT(*,.MASSUNIT.,$,.GRAM.);
#19=IFCSIUNIT(*,.TIMEUNIT.,$,.SECOND.);
#20=IFCMEASUREWITHUNIT(IFCTIMEMEASURE(3600.),#19);
#21=IFCCONVERSIONBASEDUNIT($,.TIMEUNIT.,'HOUR',#20);
#22=IFCSIUNIT(*,.THERMODYNAMICTEMPERATUREUNIT.,$,.KELVIN.);
#23=IFCSIUNIT(*,.THERMODYNAMICTEMPERATUREUNIT.,$,.DEGREE_CELSIUS.);
#24=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#25=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.0174532925199433),#24);
#26=IFCCONVERSIONBASEDUNIT($,.PLANEANGLEUNIT.,'DEGREE',#25);
#27=IFCSIUNIT(*,.POWERUNIT.,.KILO.,.WATT.);
#28=IFCSIUNIT(*,.POWERUNIT.,$,.WATT.);
#30=IFCDERIVEDUNITELEMENT(#16,1);
#31=IFCDERIVEDUNITELEMENT(#19,-1);
#32=IFCDERIVEDUNITELEMENT(#21,-1);
#33=IFCDERIVEDUNITELEMENT(#17,1);
#34=IFCDERIVEDUNITELEMENT(#18,1);
#35=IFCDERIVEDUNITELEMENT(#14,-1);
#36=IFCDERIVEDUNITELEMENT(#16,-1);
#37=IFCDERIVEDUNITELEMENT(#27,1);
#38=IFCDERIVEDUNITELEMENT(#23,-1);
#40=IFCDERIVEDUNIT((#30,#31),.VOLUMETRICFLOWRATEUNIT.,$);
#41=IFCDERIVEDUNIT((#30,#32),.VOLUMETRICFLOWRATEUNIT.,$);
#42=IFCDERIVEDUNIT((#33,#35),.USERDEFINED.,'MassPerArea');
#43=IFCDERIVEDUNIT((#34,#35),.USERDEFINED.,'GramPerArea');
#44=IFCDERIVEDUNIT((#34,#36),.USERDEFINED.,'Concentration');
#45=IFCDERIVEDUNIT((#37,#35,#38),.THERMALTRANSMITTANCEUNIT.,$);
#46=IFCMONETARYUNIT('EUR');
#47=IFCMONETARYUNIT('USD');
";

/// A file with one wall that has `P.X`: `value` in the unit `own`.
fn model(assigned: &str, value: &str, own: &str) -> Model {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCPROJECT('1aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,#2);\n#2=IFCUNITASSIGNMENT(({assigned}));\n{UNITS}\
         #100=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'W',$,$,$,$,$,$);\n#101=IFCPROPERTYSINGLEVALUE('X',$,{value},{own});\n#102=IFCPROPERTYSET('2aS3BCk291UvhgP2a6eflL',$,'P',$,(#101));\n\
         #103=IFCRELDEFINESBYPROPERTIES('3aS3BCk291UvhgP2a6eflL',$,$,$,(#100),#102);\nENDSEC;\nEND-ISO-10303-21;\n"
    );
    Model::from_bytes(text.into_bytes()).unwrap()
}

#[test]
fn a_value_and_its_unit_agree_everywhere() {
    // units of the project, the value, its own unit, shown as
    let cases: &[(&str, &str, &str, f64, &str)] = &[
        // SI with a prefix, conversion based
        ("#10", "IFCLENGTHMEASURE(2.)", "#11", 2000.0, "mm"),
        ("#11", "IFCLENGTHMEASURE(3.)", "#13", 0.9144, "m"),
        ("#13", "IFCLENGTHMEASURE(0.9144)", "#11", 3.0, "ft"),
        ("#14", "IFCAREAMEASURE(5000000.)", "#15", 5.0, "m²"),
        ("#17", "IFCMASSMEASURE(5000.)", "#18", 5.0, "kg"),
        ("#27", "IFCPOWERMEASURE(1500.)", "#28", 1.5, "kW"),
        ("#26", "IFCPLANEANGLEMEASURE(1.5707963267949)", "#24", 90.0, "°"),
        // an offset
        ("#23", "IFCTHERMODYNAMICTEMPERATUREMEASURE(293.15)", "#22", 20.0, "°C"),
        ("#22", "IFCTHERMODYNAMICTEMPERATUREMEASURE(20.)", "#23", 293.15, "K"),
        // derived
        ("#40", "IFCVOLUMETRICFLOWRATEMEASURE(3600.)", "#41", 1.0, "m³/s"),
        ("#41", "IFCVOLUMETRICFLOWRATEMEASURE(1.)", "#40", 3600.0, "m³/h"),
        // the project has no unit of the kind: the SI one, derived ones included
        ("#10", "IFCTIMEMEASURE(2.)", "#21", 7200.0, "s"),
        ("#10", "IFCTHERMODYNAMICTEMPERATUREMEASURE(20.)", "#23", 293.15, "K"),
        ("#10", "IFCVOLUMETRICFLOWRATEMEASURE(3600.)", "#41", 1.0, "m³/s"),
        ("#10", "IFCTHERMALTRANSMITTANCEMEASURE(0.002)", "#45", 2.0, "W/(m²·K)"),
        ("#10", "IFCREAL(500.)", "#44", 0.5, "kg/m³"),
        // .USERDEFINED. units of the same make are converted, others are not
        ("#42", "IFCREAL(500.)", "#43", 0.5, "kg/m²"),
        ("#42", "IFCREAL(500.)", "#44", 0.5, "kg/m³"),
        ("#43", "IFCREAL(500.)", "#44", 0.5, "kg/m³"),
        // no rate between currencies: the value stays in its own
        ("#46", "IFCMONETARYMEASURE(5.)", "#47", 5.0, "USD"),
        // without a unit of its own
        ("#10", "IFCLENGTHMEASURE(2000.)", "$", 2000.0, "mm"),
    ];
    let field = ["P.X".to_string()];
    for &(assigned, value, own, want, unit) in cases {
        let case = format!("{value} in {own}, project {assigned}");
        let near = |x: f64| (x - want).abs() <= 1e-9 * want;
        let m = model(assigned, value, own);
        let units = Units::of(&m);
        let walls = || Query { types: vec!["IfcWall".into()], ..Query::default() };
        let mut shown = String::new();
        walls().run(&m, |r| { shown = r.get("P.X").unwrap().to_text(); true }).unwrap();
        assert!(near(shown.parse().unwrap()), "{case}: shown as {shown}, not {want}");
        assert_eq!(field_units(&m, &units, &field), [(field[0].clone(), unit.to_string())], "{case}");
        let sum = group(&m, &walls(), &["type".into()], &field).unwrap()[0].2[0];
        assert!(near(sum), "{case}: adds up to {sum}");
        for (filter, count) in [(format!("P.X>{}", want * 0.999), 1), (format!("P.X>{}", want * 1.001), 0)] {
            let q = Query { filters: vec![Filter::parse(&filter).unwrap()], ..walls() };
            assert_eq!(q.count(&m).unwrap(), count, "{case}: {filter}");
        }
        // what formulas and rules compute with
        if let Some(own) = own.strip_prefix('#') {
            let raw: f64 = value[value.find('(').unwrap() + 1..value.len() - 1].parse().unwrap();
            let ruled = units.in_project_unit(&m, own.parse().unwrap(), raw).unwrap_or(raw);
            assert!(near(ruled), "{case}: rules see {ruled}");
        }
    }
}
