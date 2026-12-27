//! A small IFC4 model where every answer is known: walls with openings
//! filled by doors, a door type with its own properties and a
//! classification, materials, a space with a boundary, two ducts with ports
//! (one connected pair, one open port) and a supply-air system.
#![allow(dead_code)]

use ifcnext::Model;

pub const DATA: &str = r#"
#1=IFCPROJECT(@,$,'Proj',$,$,$,$,$,#2);
#2=IFCUNITASSIGNMENT((#3,#4,#5));
#3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#4=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);
#5=IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.);
#10=IFCSITE(@,$,'Site',$,$,$,$,$,.ELEMENT.,$,$,$,$,$);
#11=IFCBUILDING(@,$,'Bldg',$,$,$,$,$,.ELEMENT.,$,$,$);
#12=IFCBUILDINGSTOREY(@,$,'Level 1',$,$,$,$,$,.ELEMENT.,0.);
#13=IFCBUILDINGSTOREY(@,$,'Level 2',$,$,$,$,$,.ELEMENT.,3000.);
#14=IFCRELAGGREGATES(@,$,$,$,#1,(#10));
#15=IFCRELAGGREGATES(@,$,$,$,#10,(#11));
#16=IFCRELAGGREGATES(@,$,$,$,#11,(#12,#13));
#17=IFCSPACE(@,$,'101',$,$,$,$,'Office',.ELEMENT.,.SPACE.,$);
#18=IFCRELAGGREGATES(@,$,$,$,#12,(#17));
#20=IFCWALL(@,$,'W1',$,$,$,$,$,$);
#21=IFCWALL(@,$,'W2',$,$,$,$,$,$);
#22=IFCWALL(@,$,'W3',$,$,$,$,$,$);
#30=IFCDOOR(@,$,'D1',$,$,$,$,'D-001',2100.,900.,$,$,$);
#31=IFCDOOR(@,$,'D2',$,$,$,$,'D-002',2100.,800.,$,$,$);
#32=IFCDOOR(@,$,'D3',$,$,$,$,'D-001',2100.,1000.,$,$,$);
#33=IFCDOOR(@,$,'D4',$,$,$,$,$,2100.,900.,$,$,$);
#40=IFCRELCONTAINEDINSPATIALSTRUCTURE(@,$,$,$,(#20,#21,#30,#31,#32),#12);
#41=IFCRELCONTAINEDINSPATIALSTRUCTURE(@,$,$,$,(#22,#33),#13);
#50=IFCOPENINGELEMENT(@,$,'O1',$,$,$,$,$,.OPENING.);
#51=IFCOPENINGELEMENT(@,$,'O2',$,$,$,$,$,.OPENING.);
#52=IFCRELVOIDSELEMENT(@,$,$,$,#20,#50);
#53=IFCRELVOIDSELEMENT(@,$,$,$,#21,#51);
#54=IFCRELFILLSELEMENT(@,$,$,$,#50,#30);
#55=IFCRELFILLSELEMENT(@,$,$,$,#51,#31);
#60=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('EI60'),$);
#61=IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCBOOLEAN(.T.),$);
#62=IFCPROPERTYSET(@,$,'Pset_WallCommon',$,(#60,#61));
#63=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#20),#62);
#64=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL(''),$);
#65=IFCPROPERTYSET(@,$,'Pset_WallCommon',$,(#64));
#66=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#21),#65);
#70=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('EI30'),$);
#71=IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCBOOLEAN(.T.),$);
#72=IFCPROPERTYSINGLEVALUE('ThermalTransmittance',$,IFCTHERMALTRANSMITTANCEMEASURE(2.5),$);
#73=IFCPROPERTYSET(@,$,'Pset_DoorCommon',$,(#70,#71,#72));
#74=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#30),#73);
#75=IFCPROPERTYSINGLEVALUE('Mark',$,IFCLABEL('M1'),$);
#76=IFCPROPERTYSINGLEVALUE('Fire Exit',$,IFCLABEL('Yes'),$);
#77=IFCPROPERTYSET(@,$,'Identity Data',$,(#75,#76));
#78=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#30,#31),#77);
#79=IFCPROPERTYSINGLEVALUE('Width',$,IFCLENGTHMEASURE(900.),$);
#80=IFCPROPERTYSET(@,$,'Dims.v2',$,(#79));
#81=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#30),#80);
#85=IFCPROPERTYSINGLEVALUE('Type Mark',$,IFCLABEL('DT-1'),$);
#86=IFCPROPERTYSET(@,$,'Identity Data',$,(#85));
#87=IFCDOORTYPE(@,$,'Single',$,$,(#86),$,$,$,.DOOR.,.SINGLE_SWING_LEFT.,$,$);
#88=IFCRELDEFINESBYTYPE(@,$,$,$,(#30,#31,#32),#87);
#90=IFCMATERIAL('Concrete',$,$);
#8901=IFCPROPERTYSINGLEVALUE('MassDensity',$,IFCMASSDENSITYMEASURE(2400.),$);
#8902=IFCMATERIALPROPERTIES('Pset_MaterialCommon',$,(#8901),#90);
#91=IFCMATERIAL('Insulation',$,$);
#92=IFCMATERIALLAYER(#90,200.,$,$,$,$,$);
#93=IFCMATERIALLAYER(#91,50.,$,$,$,$,$);
#94=IFCMATERIALLAYERSET((#92,#93),'Ext',$);
#95=IFCRELASSOCIATESMATERIAL(@,$,$,$,(#20),#94);
#96=IFCCLASSIFICATION($,$,$,'Uniclass',$,$,$);
#97=IFCCLASSIFICATIONREFERENCE($,'Pr_20_93','Doors',#96,$,$);
#98=IFCRELASSOCIATESCLASSIFICATION(@,$,$,$,(#87),#97);
#100=IFCDUCTSEGMENT(@,$,'Duct1',$,$,$,$,$,$);
#101=IFCDUCTSEGMENT(@,$,'Duct2',$,$,$,$,$,$);
#102=IFCDISTRIBUTIONPORT(@,$,'P1',$,$,$,$,.SOURCE.,$,$);
#103=IFCDISTRIBUTIONPORT(@,$,'P2',$,$,$,$,.SINK.,$,$);
#104=IFCDISTRIBUTIONPORT(@,$,'P3',$,$,$,$,.SOURCE.,$,$);
#105=IFCRELNESTS(@,$,$,$,#100,(#102));
#106=IFCRELNESTS(@,$,$,$,#101,(#103,#104));
#107=IFCRELCONNECTSPORTS(@,$,$,$,#102,#103,$);
#108=IFCDISTRIBUTIONSYSTEM(@,$,'SA-01',$,$,$,.SUPPLYAIR.);
#109=IFCRELASSIGNSTOGROUP(@,$,$,$,(#100),$,#108);
#110=IFCRELCONTAINEDINSPATIALSTRUCTURE(@,$,$,$,(#100,#101),#12);
#111=IFCRELSPACEBOUNDARY(@,$,$,$,#17,#20,$,.PHYSICAL.,.EXTERNAL.);
"#;

/// The STEP file of `data`, each `@` replaced by a distinct GlobalId.
pub fn step(data: &str) -> String {
    let mut n = 0;
    let mut body = String::with_capacity(data.len() + 1024);
    for c in data.chars() {
        if c == '@' {
            n += 1;
            body.push_str(&format!("'{n:0>22}'"));
        } else {
            body.push(c);
        }
    }
    format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{body}ENDSEC;\nEND-ISO-10303-21;\n")
}

pub fn model() -> Model {
    Model::from_bytes(step(DATA).into_bytes()).unwrap()
}
