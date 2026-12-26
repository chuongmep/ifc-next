//! The place of a model on the map, as files give it.

use ifcnext_core::georef::MapPosition;
use ifcnext_core::math::v3;
use ifcnext_core::Model;

fn model(schema: &str, unit: &str, data: &str) -> Model {
    let s = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('P',$,'P',$,$,$,$,(#20),#10);\n#10=IFCUNITASSIGNMENT((#11));\n#11=IFCSIUNIT(*,.LENGTHUNIT.,{unit},.METRE.);\n#12=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,$,$);\n#21=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Plan',2,1.E-05,$,$);\n{data}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    Model::from_bytes(s.into_bytes()).unwrap()
}

/// Where the point (10, 0, 1), in metres, is on the map; `None`: no position.
fn place(m: &Model) -> Option<[f64; 3]> {
    let p = MapPosition::of(m)?.to_map?.point(v3(10., 0., 1.));
    Some([p.x, p.y, p.z].map(|x| (x * 1e6).round() / 1e6))
}

#[test]
fn map_conversions() {
    let crs = "#90=IFCPROJECTEDCRS('EPSG:25832',$,$,$,$,$,#12);\n";
    let at = |unit: &str, data: &str| place(&model("IFC4", unit, &format!("{crs}{data}")));
    let want = Some([600_010.0, 5_300_000.0, 501.0]);
    // metres; millimetres with the scale they need, without it, and with 1, which many files have
    assert_eq!(at("$", "#91=IFCMAPCONVERSION(#20,#90,600000.,5300000.,500.,1.,0.,$);\n"), want);
    for scale in ["0.001", "$", "1."] {
        assert_eq!(at(".MILLI.", &format!("#91=IFCMAPCONVERSION(#20,#90,600000.,5300000.,500.,$,$,{scale});\n")), want, "{scale}");
    }
    // a real scale factor, and a direction that is not of length 1
    assert_eq!(at("$", "#91=IFCMAPCONVERSION(#20,#90,600000.,5300000.,500.,0.,5.,0.9996);\n"), Some([600_000.0, 5_300_009.996, 500.9996]));
    // no unit on the map: the one of the project
    let own = "#90=IFCPROJECTEDCRS('EPSG:25832',$,$,$,$,$,$);\n#91=IFCMAPCONVERSION(#20,#90,600000000.,5300000000.,500000.,$,$,$);\n";
    assert_eq!(place(&model("IFC4", ".MILLI.", own)), want);
    // that of the model, not of its plans
    let two = "#91=IFCMAPCONVERSION(#21,#90,1.,1.,1.,$,$,$);\n#92=IFCMAPCONVERSION(#20,#90,600000.,5300000.,500.,$,$,$);\n";
    assert_eq!(at("$", two), want);
    // nobody has set it
    assert_eq!(at("$", "#91=IFCMAPCONVERSION(#20,#90,0.,0.,0.,1.,0.,$);\n"), None);
    assert!(MapPosition::of(&model("IFC4", "$", "")).is_none());
}

#[test]
fn rigid_operations_scaled_conversions_and_globes() {
    let crs = "#90=IFCPROJECTEDCRS('EPSG:25832',$,$,$,$,$,#12);\n#95=IFCGEOGRAPHICCRS('EPSG:4326',$,$,$,$,$);\n";
    let of = |data: &str| MapPosition::of(&model("IFC4X3_ADD2", ".MILLI.", &format!("{crs}{data}")));
    let at = |data: &str| place(&model("IFC4X3_ADD2", ".MILLI.", &format!("{crs}{data}")));
    assert_eq!(at("#91=IFCRIGIDOPERATION(#20,#90,IFCLENGTHMEASURE(600000.),IFCLENGTHMEASURE(5300000.),500.);\n"), Some([600_010.0, 5_300_000.0, 501.0]));
    assert_eq!(at("#91=IFCMAPCONVERSIONSCALED(#20,#90,600000.,5300000.,500.,1.,0.,0.001,0.5,0.5,1.);\n"), Some([600_005.0, 5_300_000.0, 501.0]));
    let globe = of("#91=IFCRIGIDOPERATION(#20,#95,IFCPLANEANGLEMEASURE(48.1),IFCPLANEANGLEMEASURE(11.5),500.);\n").unwrap();
    assert_eq!((globe.crs.as_deref(), globe.to_map), (Some("EPSG:4326"), None));
}

#[test]
fn property_sets_of_ifc2x3() {
    let sets = "#90=IFCPROPERTYSET('A',$,'ePSet_MapConversion',$,(#91,#92,#93));\n#91=IFCPROPERTYSINGLEVALUE('Eastings',$,IFCLENGTHMEASURE(600000.),$);\n\
#92=IFCPROPERTYSINGLEVALUE('Northings',$,IFCLENGTHMEASURE(5300000.),$);\n#93=IFCPROPERTYSINGLEVALUE('OrthogonalHeight',$,IFCLENGTHMEASURE(500.),$);\n\
#94=IFCPROPERTYSET('B',$,'ePSet_ProjectedCRS',$,(#95,#96));\n#95=IFCPROPERTYSINGLEVALUE('Name',$,IFCLABEL('EPSG:25832'),$);\n#96=IFCPROPERTYSINGLEVALUE('MapUnit',$,IFCIDENTIFIER('METRE'),$);\n";
    let m = model("IFC2X3", ".MILLI.", sets);
    assert_eq!(place(&m), Some([600_010.0, 5_300_000.0, 501.0]));
    assert_eq!(MapPosition::of(&m).unwrap().crs.as_deref(), Some("EPSG:25832"));
    // from IFC4 on there is an entity for it
    assert!(MapPosition::of(&model("IFC4", ".MILLI.", sets)).is_none());
}
