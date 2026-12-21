---
title: Monitoramento Hidrológico com Sensores de Baixo Custo na Bacia do Tietê
authors:
  - Lucas Ferreira
  - Mariana Costa
  - Thiago Nascimento
year: 2025
keywords:
  - hidrologia
  - sensores IoT
  - monitoramento ambiental
  - séries temporais
lang: pt
pages: 2
fonts:
  - Times-Bold
  - Times-Italic
  - Times-Roman
source: pt-figures-two-column.pdf
tags: [article]
---

# Monitoramento Hidrológico com Sensores de Baixo Custo na Bacia do Tietê

Lucas Ferreira, Mariana Costa, Thiago Nascimento

*Laboratório de Engenharia Ambiental, Universidade Estadual Paulista, 2025*

> [!abstract] Resumo
> Eventos extremos de precipitação exigem redes telemétricas densas capazes de emitir alertas antecipados de cheia em bacias urbanas. Este trabalho avalia uma malha de cinco estações ultrassônicas de baixo custo instaladas ao longo de um trecho médio da bacia do Tietê durante doze meses contínuos. Os dados coletados apresentaram correlação superior a 0,96 em relação às réguas limnimétricas oficiais.

## 1. Introdução

O adensamento urbano nas margens da bacia do Tietê intensificou o escoamento superficial e encurtou o tempo de concentração das cheias. Estações fluviométricas convencionais oferecem elevada precisão, porém seu custo de implantação restringe a cobertura espacial em tributários secundários.

Sensores ultrassônicos acoplados a microcontroladores de baixo consumo permitem ampliar a densidade de observações com transmissão via rádio LoRaWAN. Contudo, interferências térmicas, vegetação flutuante e falhas de energia exigem rotinas robustas de calibração e filtragem antes da assimilação em modelos hidrológicos.

## 2. Rede de Sensores e Coleta

Cinco pontos estratégicos foram instrumentados ao longo de 42 km de calha principal e um afluente urbano. Cada nó registra a distância até a lâmina d'água a cada cinco minutos, envia pacotes compactados ao concentrador local e mantém armazenamento redundante em cartão microSD por até trinta dias.

![[assets/monitoramento-hidrologico-com-sensores-de-baixo-custo-na-bacia-do-tiete/fig-1.png]]
*Figura 1: Distribuição espacial das cinco estações telemétricas instaladas no trecho monitorado da bacia.*

A Figura 1 ilustra a disposição das estações em relação ao relevo local e à confluência do afluente norte. A alimentação fotovoltaica com baterias de fosfato de ferro-lítio manteve autonomia integral mesmo durante sequências de seis dias nublados consecutivos no outono.

Todas as leituras brutas são compensadas pela temperatura ambiente medida no mesmo invólucro, corrigindo a variação da velocidade do som no ar entre madrugadas frias e tardes de verão.

![[assets/monitoramento-hidrologico-com-sensores-de-baixo-custo-na-bacia-do-tiete/fig-2.png]]
*Figura 2: Série temporal comparativa entre precipitação mensal acumulada (barras) e nível médio do rio (linha) ao longo de 2024.*

## 3. Análise das Séries Temporais

A Figura 2 evidencia a forte sazonalidade hidrológica da bacia ao longo do ciclo anual. Entre janeiro e março, acumulados mensais acima de 175 mm elevaram o nível médio do canal para além de 3,6 m, enquanto o período seco entre junho e agosto manteve cotas estáveis abaixo de 1,8 m.

### 3.1 Calibração em Campo

Campanhas mensais de validação compararam as leituras dos sensores com réguas topográficas niveladas. O erro médio absoluto permaneceu em 1,4 cm, valor plenamente compatível com aplicações de alerta municipal e calibração de modelos chuva-vazão.

### 3.2 Detecção de Anomalias

Um filtro de mediana móvel com janela de quinze minutos descartou 99,2% dos ecos espúrios provocados por folhas e detritos sob os sensores, preservando a inclinação real das ondas de cheia durante chuvas convectivas intensas.

## 4. Conclusão

Redes de sensores de baixo custo demonstram maturidade técnica para complementar estações hidrológicas tradicionais em bacias urbanizadas. A disponibilização aberta das séries temporais e dos esquemas eletrônicos favorece a replicação em outros municípios brasileiros sujeitos a alagamentos recorrentes.

## Referências

- [1] C. E. M. Tucci. Gestão de águas pluviais urbanas. *Ministério das Cidades*, Brasília, 2005.
- [2] A. R. Santos, P. Mendes e F. Lima. Telemetria LoRaWAN aplicada ao monitoramento de córregos urbanos. *Revista Brasileira de Recursos Hídricos*, 28:e14, 2023.
- [3] J. Collischonn e R. Tassi. *Introduzindo Hidrologia*. IPH/UFRGS, Porto Alegre, 2010.
- [4] M. Oliveira e D. Braga. Calibração térmica de transdutores ultrassônicos em campo. *Anais do Simpósio Brasileiro de Recursos Hídricos*, 2024.
